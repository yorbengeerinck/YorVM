# Strategy and direction of YorVM

Status: 10 November 2026. Based on an external analysis (universal
VM runtime) and on what YorVM can already do.

## Position

YorVM is a desktop hypervisor on top of QEMU and the native hypervisor of the
host. The value is not in its own hypervisor or a nicer shell, but in three
things that are hard to copy together:

1. **Native first, everywhere** (WHPX, KVM, HVF; TCG only as a last resort).
2. **Import that works**: an existing VM starts with as little manual work as
   possible, and otherwise an honest report.
3. **Measured knowledge**: the test matrix (docs/PARITY.md) and the bug log
   (docs/BUGS.md) only contain what has really been tried.

## What we deliberately do not do

- No writing of our own hypervisor or CPU emulator. QEMU and the native APIs
  are enough as long as measurements do not show otherwise.
- No promise that every VM runs at native speed everywhere. A CPU architecture
  other than the host's needs translation (see FEATURES.md, native first,
  point 5). We say that in advance.
- No free heavy cloud capacity. Running remotely only comes after phase 4,
  first on the user's own machines.
- GPU passthrough is not part of the first promise (phase 4).

## Order

1. Finish phase 2 and prove it (TPM Windows x64 is done).
2. Phase 3: smooth screen, import that works, native-first test matrix.
3. Phase 4: seamless, GPU passthrough, remote management.
4. A business variant (migration for teams, reporting, support) only once
   there is a paying pilot. The engine is the same; selling is different work.

## Before anything is sold

- **License.** QEMU is GPL. We ship a patched QEMU (patches 0001 to
  0003), so the corresponding source code must be available. YorVM starts QEMU
  as a separate process. Have this checked legally before a price is set.
- **Windows.** A guest needs its own Windows license. YorVM does not provide one.
- **Measure the key numbers with real users**: percentage of imported VMs that
  start without intervention, percentage after automatic repair, time to the
  first successful start.
- **First talk to 15 to 20 people** who recently had to move a VM (what, where
  to, how many hours, what went wrong) before there is a price model.
  The figures in the external analysis (Gartner, CloudBolt) have not been
  checked by us and only apply as an indication.
