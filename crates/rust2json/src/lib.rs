use std::fs;
use std::io::Write;
use std::path::Path;

use proc_macro2::Span;
use quote::ToTokens;
use serde::Serialize;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, ExprLit, File, ImplItem, Item, Lit, Meta, TraitItem, Type};
use walkdir::WalkDir;

#[derive(Debug, Serialize)]
pub struct IndexEntry {
    pub kind: String,
    pub name: String,
    /// Source-level name for associated functions and items in inline modules.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qualified_name: Option<String>,
    pub file: String,
    pub line_start: u32,
    pub line_end: u32,
    pub signature: String,
    pub doc_summary: Option<String>,
    pub doc: Option<String>,
}

pub fn build_index(project_root: &Path) -> Result<Vec<IndexEntry>, Box<dyn std::error::Error>> {
    let src_root = project_root.join("src");
    if !src_root.is_dir() {
        return Err(format!("{} is not a directory", src_root.display()).into());
    }

    let mut entries = Vec::new();

    for entry in WalkDir::new(&src_root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_file() && e.path().extension().map(|ext| ext == "rs").unwrap_or(false)
        })
    {
        let path = entry.into_path();
        let relative = path
            .strip_prefix(project_root)
            .unwrap_or(&path)
            .to_path_buf();

        let content = fs::read_to_string(&path)?;
        let parsed: File = syn::parse_file(&content)?;

        let mut file_entries = index_file(&relative, &parsed);
        entries.append(&mut file_entries);
    }

    Ok(entries)
}

pub fn build_file_index(path: &Path) -> Result<Vec<IndexEntry>, Box<dyn std::error::Error>> {
    let content = fs::read_to_string(path)?;
    let parsed: File = syn::parse_file(&content)?;
    Ok(index_file(path, &parsed))
}

pub fn write_index_to<W: Write>(
    entries: &[IndexEntry],
    mut writer: W,
) -> Result<(), Box<dyn std::error::Error>> {
    serde_json::to_writer_pretty(&mut writer, entries)?;
    writer.flush()?;
    Ok(())
}

fn index_file(path: &Path, parsed: &File) -> Vec<IndexEntry> {
    let mut entries = Vec::new();
    index_items(path, &parsed.items, "", &mut entries);
    entries
}

fn index_items(path: &Path, items: &[Item], module: &str, entries: &mut Vec<IndexEntry>) {
    for item in items {
        match item {
            Item::Mod(item) => {
                let name = item.ident.to_string();
                entries.push(build_entry(
                    "module",
                    &name,
                    module,
                    path,
                    item.span(),
                    &item.attrs,
                    module_signature(item),
                ));
                if let Some((_, items)) = &item.content {
                    index_items(path, items, &qualify(module, &name), entries);
                }
            }
            Item::Struct(item) => entries.push(build_entry(
                "struct",
                &item.ident.to_string(),
                module,
                path,
                item.span(),
                &item.attrs,
                type_signature(&item.ident.to_string(), &item.generics),
            )),
            Item::Enum(item) => entries.push(build_entry(
                "enum",
                &item.ident.to_string(),
                module,
                path,
                item.span(),
                &item.attrs,
                type_signature(&item.ident.to_string(), &item.generics),
            )),
            Item::Trait(item) => {
                let name = item.ident.to_string();
                entries.push(build_entry(
                    "trait",
                    &name,
                    module,
                    path,
                    item.span(),
                    &item.attrs,
                    trait_signature(item),
                ));
                let qualifier = qualify(module, &name);
                for member in &item.items {
                    if let TraitItem::Fn(method) = member {
                        entries.push(build_function_entry(
                            path,
                            &qualifier,
                            &method.sig,
                            method.span(),
                            &method.attrs,
                        ));
                    }
                }
            }
            Item::Fn(item) => entries.push(build_function_entry(
                path,
                module,
                &item.sig,
                item.span(),
                &item.attrs,
            )),
            Item::Impl(item) => {
                entries.push(build_entry(
                    "impl",
                    &impl_name(item),
                    "",
                    path,
                    item.span(),
                    &item.attrs,
                    impl_signature(item),
                ));
                let qualifier = impl_qualifier(module, item);
                for member in &item.items {
                    if let ImplItem::Fn(method) = member {
                        entries.push(build_function_entry(
                            path,
                            &qualifier,
                            &method.sig,
                            method.span(),
                            &method.attrs,
                        ));
                    }
                }
            }
            _ => {}
        }
    }
}

fn build_function_entry(
    path: &Path,
    qualifier: &str,
    signature: &syn::Signature,
    span: Span,
    attrs: &[Attribute],
) -> IndexEntry {
    build_entry(
        "fn",
        &signature.ident.to_string(),
        qualifier,
        path,
        span,
        attrs,
        signature.to_token_stream().to_string(),
    )
}

fn build_entry(
    kind: &str,
    name: &str,
    qualifier: &str,
    file: &Path,
    span: Span,
    attrs: &[Attribute],
    signature: String,
) -> IndexEntry {
    let (doc_summary, doc) = extract_docs(attrs);
    let (line_start, line_end) = line_range(span);

    IndexEntry {
        kind: kind.to_string(),
        name: name.to_string(),
        qualified_name: (!qualifier.is_empty()).then(|| qualify(qualifier, name)),
        file: file.to_string_lossy().into_owned(),
        line_start,
        line_end,
        signature,
        doc_summary,
        doc,
    }
}

fn qualify(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}::{name}")
    }
}

fn impl_qualifier(module: &str, item: &syn::ItemImpl) -> String {
    let owner = match item.self_ty.as_ref() {
        Type::Path(ty) if ty.qself.is_none() => {
            // Use the type path without generic arguments, as in `Vec::new`.
            let path = &ty.path;
            let segments: Vec<_> = path
                .segments
                .iter()
                .map(|seg| seg.ident.to_string())
                .collect();
            let name = segments.join("::");
            if path.leading_colon.is_some() {
                format!("::{name}")
            } else if segments.len() == 1 {
                qualify(module, &name)
            } else {
                name
            }
        }
        ty => ty.to_token_stream().to_string(),
    };
    match &item.trait_ {
        Some((_, trait_path, _)) => {
            let trait_name = trait_path
                .to_token_stream()
                .to_string()
                .replace(" :: ", "::");
            format!("<{owner} as {trait_name}>")
        }
        None => owner,
    }
}

fn line_range(span: Span) -> (u32, u32) {
    let start = span.start();
    let end = span.end();
    (start.line as u32, end.line as u32)
}

fn extract_docs(attrs: &[Attribute]) -> (Option<String>, Option<String>) {
    let mut docs = Vec::new();

    for attr in attrs {
        if !attr.path().is_ident("doc") {
            continue;
        }

        if let Meta::NameValue(meta) = &attr.meta {
            if let Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) = &meta.value
            {
                docs.push(lit.value());
            }
        }
    }

    if docs.is_empty() {
        return (None, None);
    }

    let doc = docs.join("\n");
    let doc_summary = docs.iter().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });

    (doc_summary, Some(doc))
}

fn type_signature(name: &str, generics: &syn::Generics) -> String {
    if generics.params.is_empty() {
        name.to_string()
    } else {
        format!("{} {}", name, generics.to_token_stream())
    }
}

fn trait_signature(item: &syn::ItemTrait) -> String {
    if item.generics.params.is_empty() {
        format!("trait {}", item.ident)
    } else {
        format!("trait {} {}", item.ident, item.generics.to_token_stream())
    }
}

fn module_signature(item: &syn::ItemMod) -> String {
    if item.content.is_some() {
        format!("mod {}", item.ident)
    } else {
        format!("mod {};", item.ident)
    }
}

fn impl_signature(item: &syn::ItemImpl) -> String {
    let self_ty = item.self_ty.to_token_stream();
    let mut parts = vec!["impl".to_string()];

    if !item.generics.params.is_empty() {
        parts.push(item.generics.to_token_stream().to_string());
    }

    if let Some((_, path, _)) = &item.trait_ {
        parts.push(path.to_token_stream().to_string());
        parts.push("for".to_string());
    }

    parts.push(self_ty.to_string());

    parts.join(" ")
}

fn impl_name(item: &syn::ItemImpl) -> String {
    if let Some((_, path, _)) = &item.trait_ {
        format!(
            "{} for {}",
            path.to_token_stream(),
            item.self_ty.to_token_stream()
        )
    } else {
        item.self_ty.to_token_stream().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn indexes_associated_functions_in_inline_modules() {
        let parsed = syn::parse_file(
            "mod api {
    struct Client<T>(T);
    trait First { fn fetch(&self); }
    trait Second { fn fetch(&self) {} }
    impl<T> Client<T> {
        /// Fetch a value.
        fn fetch(&self) {
            let _value = &self.0;
        }
    }
    impl<T> First for Client<T> { fn fetch(&self) {} }
    impl<T> Second for Client<T> { fn fetch(&self) {} }
}",
        )
        .expect("valid Rust");
        let entries = index_file(Path::new("src/lib.rs"), &parsed);
        assert_eq!(
            entries.iter().filter(|entry| entry.kind == "impl").count(),
            3
        );

        let names: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == "fn")
            .map(|entry| entry.qualified_name.as_deref().expect("qualified method"))
            .collect();
        assert_eq!(
            names,
            [
                "api::First::fetch",
                "api::Second::fetch",
                "api::Client::fetch",
                "<api::Client as First>::fetch",
                "<api::Client as Second>::fetch",
            ]
        );
        let method = entries
            .iter()
            .find(|entry| entry.qualified_name.as_deref() == Some("api::Client::fetch"))
            .expect("inherent method");
        assert_eq!(method.name, "fetch");
        assert_eq!((method.line_start, method.line_end), (6, 9));
        assert_eq!(method.doc.as_deref(), Some(" Fetch a value."));
        assert!(method.signature.starts_with("fn fetch"));
    }

    #[test]
    fn extracts_docs() {
        let attrs: Vec<Attribute> = syn::parse_quote! {
            #[doc = " Line one "]
            #[doc = ""]
            #[doc = "Line two"]
        };

        let (summary, doc) = extract_docs(&attrs);
        assert_eq!(summary.as_deref(), Some("Line one"));
        assert_eq!(doc.as_deref(), Some(" Line one \n\nLine two"));
    }

    #[test]
    fn builds_index_for_single_file() -> Result<(), Box<dyn std::error::Error>> {
        let mut path = std::env::temp_dir();
        let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        path.push(format!("rust2json_test_{unique}.rs"));

        let source = r#"
            /// Docs for foo.
            pub fn foo() {}

            struct Bar;
        "#;
        fs::write(&path, source)?;

        let entries = build_file_index(&path)?;
        fs::remove_file(&path)?;

        let mut names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["Bar", "foo"]);

        let foo_entry = entries.iter().find(|entry| entry.name == "foo").unwrap();
        assert_eq!(foo_entry.kind, "fn");
        assert!(
            foo_entry
                .file
                .ends_with(path.file_name().unwrap().to_string_lossy().as_ref())
        );

        Ok(())
    }
}
