# aai-retools

Read-only, static reverse-engineering tools for AI employees with the
Reverse Engineer job: interoperability work, security research, debugging and
compatibility analysis of binaries, file formats and archives.

Every tool implements `aai_tools::Tool` and runs behind the normal
gatekeeper (permission, schema, approval policy, timeout, audit log).

| Tool id | What it does |
|---|---|
| `re.identify` | File type from magic bytes (PE, ELF, Mach-O, fat Mach-O, Java class, ZIP family, PDF, images, compressed formats, OLE/MSI, LNK, DEX, WASM, SQLite, tar, text), size, MD5, SHA-1, SHA-256. |
| `re.headers` | PE: machine, PE32/PE32+, DLL flag, timestamp (raw and UTC), subsystem, ASLR/DEP/CFG flags, image base, entry point, linker version, sections (permissions, characteristics, entropy), imports grouped by DLL, exports, .NET CLR header presence, Authenticode signature presence (not verified), TLS directory, Rich header, PDB path. ELF and Mach-O: format, architecture, kind, entry, sections with entropy, imports, exports, build id / Mach-O UUID. Fat Mach-O: the architectures. Plus a list of anomalies (W+X sections, packed-looking sections, entry point outside code, zero or future timestamps). |
| `re.strings` | ASCII and UTF-16LE strings with offsets, minimum length, bounded output, and a classifier for strings of interest: URLs, IPv4 addresses, emails, registry keys, file paths, base64-looking blobs. |
| `re.hexdump` | Up to 4096 bytes from any offset, hex + ASCII. Reads only that range. |
| `re.entropy` | Whole-file entropy, per-window entropy (at most 256 windows) and per-section entropy for executables. |
| `re.diff` | Byte-level comparison of two files (sizes, SHA-256, differing ranges) and, for two executables, a section-by-section comparison. |
| `re.archive_list` | ZIP-family archive entries from the central directory: names, sizes, method, encryption, timestamps, and warnings for path traversal, symlinks and zip-bomb ratios. Nothing is decompressed or extracted. |
| `re.tools_detect` | Whether Ghidra (headless), radare2, ILSpy CLI (`ilspycmd`) and jadx are installed. Looks for files only. |

## Safety, enforced in code

- **Never executes anything.** No tool starts a process, loads a library,
  maps an image for execution, installs, decompresses or writes. The parsers
  only read bytes from a buffer. `re.tools_detect` checks whether files
  exist; it does not run them.
- **Paths.** Each path goes through the run's `Workspace::resolve_checked`
  (rejects `..`, absolute paths outside the root, drive changes, UNC and
  device paths, alternate data streams, links and junctions that lead out,
  and sensitive files such as `.env` unless the employee holds
  `fs.sensitive`). The canonical target is checked again: it must be inside
  the run's workspace and, when roots were passed to `register_re_tools`,
  inside one of them. Only regular files are read. The workspace guard's
  stated limits apply (a pre-existing hard link cannot be detected; there is
  a window between resolving and opening).
- **Size caps.** Files above `ReLimits::max_file_bytes` (default 64 MiB) are
  refused with a clear error; `re.hexdump` reads only its range (at most
  4096 bytes). Every listing has its own cap (sections 96, imports 800,
  exports 600, strings 5000, diff ranges 200, archive entries 1000, windows
  256) and the text stays under 56 KiB; the tools say when they cut.
- **Untrusted output.** Every result is `ToolOutput::untrusted`, so the
  gatekeeper wraps it with `aai_tools::fence_untrusted` and defuses fake
  fence tags. Strings, section names, import names, PDB paths and archive
  entry names all come from the file and can carry prompt injections; the
  tests `injected_instructions_in_strings_stay_inside_the_fence` check that
  they cannot close the fence.
- **Hostile input.** Parse failures are tool errors with a message, never
  panics. Tests feed truncated, bit-flipped and random files with valid magic
  numbers to every tool. Analysis runs on the blocking thread pool.

## Dependencies

| Crate | New? | Why |
|---|---|---|
| `object` 0.41 | **New** | Read-only parser for PE, ELF and Mach-O, maintained by the gimli-rs project (the same parser `std`'s backtraces and many Rust tools use). Built with `default-features = false` and only `read_core`, `std`, `elf`, `macho`, `pe`: no compression (`flate2`/`ruzstd`), no writing, no wasm, archive, xcoff or goff. Its only dependency is `memchr`, already in the tree. Writing PE/ELF/Mach-O parsers by hand would be more code to audit against hostile input. |
| `zip` 9 | No (aai-skills) | Reads the central directory for `re.archive_list`. No features: nothing can be decompressed. |
| `md-5`, `sha1`, `sha2` 0.11 | No | Hashes for `re.identify` and `re.diff`. |

## External programs (detected, not run)

`re.tools_detect` looks on `PATH`, in `%USERPROFILE%\.dotnet\tools`, and in
Program Files, `%LOCALAPPDATA%\Programs`, the user folder, `~\tools`,
`~\scoop\apps`, `C:\tools` (and `/opt`, `/usr/local`, `/usr/share` on Unix)
for:

| Program | Files looked for |
|---|---|
| Ghidra headless | `analyzeHeadless(.bat)` on PATH, or `ghidra*/support/analyzeHeadless(.bat)` |
| radare2 | `radare2(.exe)`, `r2(.exe)` on PATH, or `radare2*/bin/radare2(.exe)` |
| ILSpy CLI | `ilspycmd(.exe)` on PATH or in the .NET tools folder |
| jadx | `jadx(.bat)` on PATH, or `jadx*/bin/jadx(.bat)` |

### How wrappers would run them later

Not implemented. Running a decompiler is running a program with the user's
privileges against hostile input, so it must not be a `re.*` tool. A later
wrapper should:

1. Build the command line in code from a fixed template per program (never
   from model text), with the input file resolved through the same guard as
   here and an output folder inside the workspace, for example
   `analyzeHeadless <ws>/re-out/ghidra proj -import <file> -scriptPath <fixed> -postScript <fixed> -readOnly -deleteProject`,
   `radare2 -q -c "aaa; afl; pdf @ main" -- <file>` (no `-w`, no `#!pipe`,
   no `!` commands), `ilspycmd -p -o <ws>/re-out/ilspy <file>`,
   `jadx -d <ws>/re-out/jadx <file>`.
2. Submit it through `shell.run` (the `aai-tools` approval-gated shell path):
   these programs are not on the developer allowlist, so the call is High
   risk, needs `shell.unrestricted`, and the company's approval policy holds
   it for a person under the default policy. The process gets no stdin, a
   scrubbed environment, capped output and a timeout that kills its process
   tree; that is a path check and resource limit, not an OS sandbox.
3. Treat everything the program prints or writes (decompiled code, symbol
   names, strings) as untrusted output and fence it.
4. Prefer running these programs inside a VM or Windows Sandbox for samples
   that may be malicious; the shell path does not isolate them.

## Wiring

See [WIRING.md](WIRING.md).
