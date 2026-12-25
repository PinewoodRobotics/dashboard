PWRUP Dashboard {version} for macOS

FIRST LAUNCH

1. Move "PWRUP Dashboard.app" to Applications.
2. The app is not signed by Apple, so macOS will not open it the first time.
   macOS 15 or later: double-click the app and click Done. Open System Settings,
   Privacy & Security, scroll down to "PWRUP Dashboard was blocked" and click
   Open Anyway, then confirm.
   macOS 14 or earlier: Control-click (or right-click) the app, choose Open, then
   click Open.
   After that it opens normally.
3. If macOS says the app is damaged and cannot be opened, run this once in
   Terminal, then open it again:
     xattr -dr com.apple.quarantine "/Applications/PWRUP Dashboard.app"
4. If macOS asks to let it find devices on your local network, click Allow: that
   is how it reaches the robot.

ROBOT OR REPLAY

Opened by double-click, the app connects to the robot of the saved connection
settings. Other ways to start it, from Terminal:
  open "/Applications/PWRUP Dashboard.app" --args --nt-host=HOST
    connects to another robot or a simulator
  open "/Applications/PWRUP Dashboard.app" --args --replay /path/to/run.wpilog
    plays a recorded robot log once at normal speed, then stops, and never
    connects. There are no replay controls; only the F3 overlay shows that it is
    a replay.

Quit with Command-Q.

LOGS

~/Library/Logs/PWRUP Dashboard/comp-gpui.log, and comp-gpui.previous.log for the
run before.
