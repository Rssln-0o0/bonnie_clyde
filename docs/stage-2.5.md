# Stage 2.5 | Universal Windows development build

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

For subsequent outfit support see [Stage 2.6 U5](stage-2.6-u5.md). The following describes the original Stage 2.5 build.

One DLL contains the game adapters and one co-op core. Each process must run one copy. The separate W2 and legacy builds remain available for regression checks. See [installation and rollback](../tools/unified/INSTALL.md) and [upstream credits](../ATTRIBUTION.md).

| Phase | Change and verification | Remaining evidence |
| --- | --- | --- |
| U0 | Compared Wanted Together 0dc97ba, WingVIn 602a0a2 and ViceHook 8de01f3. Separated native invocation from optional customization providers. | Recheck after host updates. |
| U1 | A process lease and runtime selection route game services to the active loader. Tested duplicate acquisition and release. | Verify clean shutdown in each real loader. |
| U2 | VODKA can start the standalone host with its own script ticks, native calls, settings and input. Executable selection restricts startup. | Test a supported VODKA executable. The optional image fixture was unavailable. |
| U3 | WingVIn keeps its SDK callbacks and Larp uses its API table. Tested WingVIn mock lifecycle and invalid headers. | Verify launcher discovery and callbacks with this DLL. |
| U4 | The same library exposes the loader entry points. The optional ASI path uses ViceHook. Checked exports in ten fresh processes. | Verify each loader selects exactly one runtime. |
| U5 (partial) | Outfit transfer requires both peers to offer it. A manual solo check can copy and release a temporary local collection. Tests cover refusal and cleanup. | A local collection handle has no meaning on the other PC. Verify portable worn-item identifiers, streaming, application and restoration before advertising standalone support. |
| U6 (partial) | Vehicle parts and plates negotiate independently. Filter invalid plates and passenger or entry updates. Tested capability combinations and driver rules. | Verify installed part identifiers and plate text read/write on disposable replicas. Plate type alone is insufficient. |
| U7 | Integrated standalone drawing, keyboard and controller handling, scaling, themes, partner tags and customization diagnostics. | Check focus changes, recording, frame times and controller behavior in game. |
| U8 | Packaging verifies metadata, DLL exports, bundled notices and archive bytes. The launcher manifest starts disabled. | Private debug build only. |
| U9 (partial) | Universal tests passed 450, one ignored. WingVIn W2 passed 402. Standard workspace passed 570, two ignored. Suites overlap. UDP tests exercise loader profiles in both directions on loopback. | Real clients, mixed loaders, reconnects and extended sessions remain open. |

## Rebuild

Use Windows x64 MSVC, PowerShell, Rust, Python 3.11 or later and a local WingVIn checkout pinned to 602a0a24fba9b6c0b42326d4a5790169b5b941bc. Cargo dependencies must already be cached. Choose a new output directory.

~~~powershell
.\tools\unified\build.ps1 -Upstream C:\src\WingVIn -Out C:\temp\bc-universal
~~~

## Validation order

Run the solo steps in the installation guide before using a partner. Start with matching loaders, then pair WingVIn with VODKA and Larp in both host directions. Record both runtime names, optional capability masks, visibility on each side, vehicle entry and exit, reconnect results and any frame time changes. Do not share raw addresses, plate text or saves. Keep a feature disabled if either peer lacks its provider. Existing ViceHook-backed customization requires the optional ASI path on compatible peers.
