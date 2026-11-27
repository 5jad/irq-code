# Security policy

## Scope

IRQ's security claims are listed, with their limits, in
[`docs/threat-model.md`](docs/threat-model.md). In short: programs reach files only
through a host-granted `Dir` capability, effects are checked statically, and the
compiler itself contains no `unsafe` code (`#![forbid(unsafe_code)]` in every crate).
IRQ is **not** an operating-system sandbox.

Examples of what counts as a vulnerability:

- an IRQ program that reads or writes outside the directory it was granted;
- a program that passes `irq check` but performs file IO without declaring
  `reads: fs` / `writes: fs`;
- generated Rust whose behaviour differs from IRQ semantics (the reference
  interpreter in `crates/irq-interp` and its differential tests define it);
- `irq verify` reporting `proven` for a contract that a concrete input violates;
- a crash, hang or unbounded memory use in the compiler on any input file.

Known, documented gaps (TOCTOU with a concurrent writer, hard links, no memory
limit) are not new reports, but improvements are welcome.

## Reporting

Please do not open a public issue for an undisclosed vulnerability. Use GitHub's
private vulnerability reporting for this repository ("Security" tab, "Report a
vulnerability"). Include a minimal `.irq` file and the exact command.

## Supported versions

Only the latest commit on the main branch is supported until a 1.0 release.
