PWRUP Dashboard {version} for Windows

FIRST LAUNCH

1. Extract the whole zip (right-click it, Extract All). The app needs the files
   next to it, so do not start it from inside the zip.
2. Double-click comp-gpui.exe in the extracted "PWRUP Dashboard" folder.
3. The app is not signed, so Windows SmartScreen may say "Windows protected your
   PC". Click "More info", then "Run anyway". It asks only once.

ROBOT OR DEMO

Opened by double-click, the app plays a simulated lap, marked DEMO. To connect,
start it with a flag, from a terminal in this folder:
  .\comp-gpui.exe --live
    connects to the robot of the saved connection settings
  .\comp-gpui.exe --nt-host=HOST
    connects to another robot or a simulator
  --demo plays the simulated lap (the default)
For a shortcut that always connects: right-click comp-gpui.exe, Show more
options, Create shortcut. In the shortcut's Properties, add a space and --live
at the end of Target.

Quit with Ctrl+Q.

FILES

comp-gpui.exe        the dashboard
comp-renderer.exe    draws the 3D view; the dashboard starts it
models               the 3D robot and field
dxcompiler.dll and dxil.dll, if present, make the 3D view start faster.

LOGS

%LOCALAPPDATA%\PWRUP Dashboard\logs\comp-gpui.log, and comp-gpui.previous.log
for the run before.
