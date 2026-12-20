PWRUP Dashboard {version} for Windows

FIRST LAUNCH

1. Extract the whole zip (right-click it, Extract All). The app needs the files
   next to it, so do not start it from inside the zip.
2. Double-click comp-gpui.exe in the extracted "PWRUP Dashboard" folder.
3. The app is not signed, so Windows SmartScreen may say "Windows protected your
   PC". Click "More info", then "Run anyway". It asks only once.

ROBOT OR DEMO

Opened by double-click, the app connects to the robot of the saved connection
settings. Other ways to start it, from a terminal in this folder:
  .\comp-gpui.exe --nt-host=HOST
    connects to another robot or a simulator
  .\comp-gpui.exe --demo
    plays a simulated lap with no robot, marked DEMO
For a shortcut that always plays the demo: right-click comp-gpui.exe, Show more
options, Create shortcut. In the shortcut's Properties, add a space and --demo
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
