# Rules for YorVM

These rules apply to every change, by whoever makes it.

1. **Parity:** every feature works on Windows, macOS and Linux, on x86_64 and
   ARM64. See [docs/PARITY.md](docs/PARITY.md) and update that table in the
   same commit.
2. **Install nothing separately:** everything a user would otherwise have to
   install or set up is handled by the installer or the app (with at most one
   permission window from the OS). See `core/src/hostsetup.rs`.
3. **Test with real QEMU** where possible (`cargo test -p yorvm-core`).
4. **Language:** English in the app and the documentation, without long dashes
   (the English em and en dashes).
5. **Commits** under the name of Yorben Geerinck, without co-authors.
