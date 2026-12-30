# Fleetify's copy of tinyasr

[tinyasr](https://github.com/dkaraush/tinyasr) by dkaraush (Dmytro Karaush) writes down
speech on the user's own computer. Fleetify's native apps offer it in Settings → Voice,
beside Whisper.

- **Copied from** commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29), the
  newest then.
- **Licence:** Apache-2.0, the `LICENSE` of that commit. tinyasr has no `NOTICE`.
- **Why a copy:** the only release on crates.io, 0.1.0, is older, has another API and is
  under GPL-3.0-or-later. `deny.toml` allows neither that licence nor a git dependency.

## What was left out

### Code by another author from before the licence changed

tinyasr was under GPL-3.0-or-later until 2026-12-29, when its owner put it under
Apache-2.0. Before that, Bruno Gonçalves had contributed kernels for x86-64 processors
with AVX but without AVX2. The project has no contributor agreement, and we found no
statement of theirs that they agree to the new licence. So their part isn't in this copy:

- commits `d1adfce4c01c1053c1751bce51e2f79b58ed174f` and
  `516f9e03ca0cb8bb7c78aa78b9cff2c2b1e7ea64`, merged with tinyasr's pull request 3. Both
  change `src/kernels.rs`.

Nothing was written in its place. `src/kernels.rs` here is the owner's file from right
before that merge (`5ac356b`), with the owner's later changes to the file merged into it.
It differs from the file at the commit above by exactly those two commits, undone. After
the merge the owner wrote no other x86-64 kernels; of the contributed lines they changed
one, from `is_multiple_of` to `%`, and it went with the rest.

What that means: on a processor without AVX2 (Intel's from before 2013, and some cheaper
ones since) the owner's plain floating-point path runs, which is slower. Everywhere else the owner's own AVX2, AVX-VNNI,
AVX-512 and NEON kernels run, as before.

### Modules that Fleetify doesn't use

- `src/lid/`, which finds out the language that is spoken. Its C interface also has code
  that Eduard Kuzmenko contributed to the web demo in the GPL time (`be6f16d`).
- `src/tinypar.rs`, which divides long texts into paragraphs. Its tests name a folder of
  somebody whose part in it isn't clear.
- `src/ffi.rs`, `src/no_std_runtime.rs` and `include/`, the C interface.
- The web demo, the benchmark and the models. The app downloads the models it needs from
  Hugging Face (`crates/fleetify-desktop/src/voice/packs.rs`).

`src/lib.rs`, `src/file.rs` and `src/session.rs` lost the lines that used these modules, and
the example in `src/lib.rs` names its language. Some comments still mention them.

### What is Fleetify's own

`Cargo.toml`, `rustfmt.toml` and this file. The rest is as tinyasr has it.

## How to take a newer version

1. Read the licence at the new commit, and who wrote what since: `git log` for the authors,
   and tinyasr's pull requests for code that came in another way.
2. If the project has a release on crates.io under Apache-2.0, or Bruno Gonçalves's
   agreement is on record, this copy may not be needed any more.
3. Otherwise copy the files of `src/` that are here, and leave out the same parts.
   `git merge-file` does it for `src/kernels.rs`, with that file at `58acbfd` as the base,
   at `5ac356b` as ours and at the new commit as theirs.
4. Read what is new, `unsafe` code above all, and run the library's own tests in a copy
   outside of this repository: `cargo test --release --lib`.
5. Look whether the models that the app pins still load: `tinyasr::version()` is 10 here.

## Fleetify's own part

`src/kernels/sse41.rs` is written by Fleetify and is not a part of tinyasr: the integer
kernels for x86-64 processors that have SSE4.1 and no AVX2. It was written from the files
in `src/` here and the documentation of the instructions, without looking at tinyasr's own
code for such processors, which this copy leaves out. `src/kernels.rs` calls it where the
level is `X86::Sse41`. A newer copy has to keep both.
