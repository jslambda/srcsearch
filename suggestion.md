# Qualified names for Rust source search

Add qualified names to Rust source entries to distinguish common names such as
`new`, `parse`, and `build`, and make search results easier to understand.

The index already supports `qualified_name` for Python entries. Rust entries
currently leave it empty, so much of the search and display plumbing can be
reused.

## Proposed naming scheme

| Entity | Qualified name |
| --- | --- |
| Free function | `crate::parser::parse` |
| Type | `crate::client::Client` |
| Inherent method | `crate::client::Client::new` |
| Trait implementation method | `<crate::client::Client as Transport>::send` |

These examples describe source context, rather than compiler-resolved canonical
paths. In particular, a trait name such as `Transport` may retain its spelling
from the implementation declaration.

## Initial scope

Derive names from module paths and enclosing items, including inline modules,
file-based modules, and implementation blocks. Preserve the local name as a
separate field.

Defer full resolution of aliases, re-exports, macros, and conditional compilation.
Those require substantially more semantic analysis than the initial source
search feature needs.

Before implementation, define how crate roots are identified and how entries
from separate crates or targets are distinguished. The `crate::` prefix alone
does not uniquely identify an entry across a workspace.

## Search behavior

- Keep short names searchable: `new` should still find methods across types.
- Support exact qualified-name lookup.
- Support case insensitive component searches: `client new` should find `Client::new`.
- Show qualified names in text and JSON search results using the existing field.

The existing Tantivy `qualified_name` field uses `STRING` indexing. Populating it
provides an exact indexed value, but component matching also needs a tokenized
representation or equivalent query handling.

## Implementation considerations

- Check whether the Rust indexer exposes module and implementation context;
  extend extraction if necessary.
- Carry qualified names through serialization, indexing, and incremental updates.
- Define compatibility with existing indexes that lack Rust qualified names.
- Add unit tests for module paths, inherent methods, trait implementation methods,
  duplicate short names, and exact and component searches.
- Update README.md when the behavior becomes available.
- Avoid adding dependencies unless explicitly requested.

## Recommendation

Start with module paths and implementation context. This provides useful
disambiguation and better search results while keeping the feature focused on
source discovery.
