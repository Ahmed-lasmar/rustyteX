# Clean & Format BibTeX (Tier 3 WebAssembly Plugin)

This starter plugin runs inside `rustyteX`'s sandboxed `wasmi` WebAssembly runtime with zero disk or network access.

- When the active file is a `.bib` file (or the selected text contains BibTeX entries), it sorts entries alphabetically by key, normalizes indentation and entry types, replaces the buffer, and reports any duplicate citation keys.
- Otherwise (when editing `.tex` or `.typ`), it inspects project `.bib` and source files through the read-only host ABI and reports entry counts, duplicate keys, and undefined citations in the Log panel.

## Rebuild `plugin.wasm`

```bash
rustup target add wasm32-unknown-unknown
rustc --target wasm32-unknown-unknown --edition 2021 -C opt-level=z -C lto=yes -C strip=symbols --crate-type=cdylib plugin_guest.rs -o plugin.wasm
```

License: MIT.
