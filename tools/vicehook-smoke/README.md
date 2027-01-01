# ViceHook ASI regression check

In an x64 MSVC developer prompt use Python 3 and the local ViceHook SDK headers. Use only a trusted locally built ASI. The test executes the plugin in a child process.

~~~powershell
python tools/vicehook-smoke/check.py "path\to\sdk\inc" "path\to\bc_coop.asi"
~~~

Append --v030 for the unmodified v0.3.0 control. That control predates the provider messages. Both profiles run ten Windows fiber lifecycles. The core profile omits optional exports and checks F1. The extended profile checks the saved F9 binding, font draw calls and optional ViceHook provider selection. The SDK headers provide C++ declarations, while the mock supplies synthetic callbacks. Its fixed version numbers are test data.

Checks cover script and keyboard registration, initialization, 120 idle ticks per cycle, draw and input-block requests and unloading. This does not run VODKA, a real ViceHook DLL or any game native. Never install the mock DLL in a game. Temporary files are created outside the installation and removed by the test runner.

For a candidate add --footer "v0.4.5-rc.1 | Protocol 11" with the exact expected label. Check 12 verifies one matching text draw on the opening frame using both the basic and extended interface.
