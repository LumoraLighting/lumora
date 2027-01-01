# Install Lumora on a Mac

**Start with a dry run.** A new desk starts with output off. Keep the
lighting network disconnected while learning the controls. The app can
send real lighting data once you confirm the destination.

## Check your Mac

Choose **Apple menu → About This Mac**. Look for an Apple chip such as
M1, M2 or newer and macOS 14 or later. This build does not run on Intel
Macs or Windows. Python and the video tools are included. You can use the
desk offline.

## Download and open

1. Visit [Lumora releases](https://github.com/LumoraLighting/lumora/releases).
   Under **Assets**, look for a file called **Lumora-…-arm64.dmg**. If there
   is no disk image there, a public Mac build is not yet available.
2. Double-click the disk image in Downloads. Drag **Lumora** onto
   **Applications** in the window that opens. In Finder, eject the Lumora
   disk and open **Applications → Lumora**.
3. The preview has a local signature. If macOS cannot verify the developer,
   first check that you trust where this copy came from. After trying to open
   it, go to **System Settings → Privacy & Security**. Find Lumora under
   **Security**, choose **Open Anyway**, and confirm. If macOS reports
   damage or malware, stop. See [Apple's advice on opening apps](https://support.apple.com/en-us/102445).
4. Lumora opens in your browser. The menu bar icon at the top of the Mac
   screen has **Open Lumora**, **Show the log**, and **Quit Lumora**.
   Closing a browser tab leaves the desk running.

## Make your first show

1. Check that the top line says **Not sending**. Type a name and press
   **New show**. For an existing show, select its name in **Recent shows**.
   You can also choose **Open…** or drop a file on the start page. Lumora
   asks before copying it and keeps the original.
2. Find the command line in the desk. Enter each line below separately and
   press Return. This makes one dimmer, selects it, sets it to 60 percent,
   stores cue 1 and saves the show.

   ```text
   patch 1 generic-dimmer 1.1
   f 1
   dimmer 60
   store 1
   save
   ```

3. Quit from the menu bar, open Lumora again and select your show.
   Enter `c 1` to play the cue in the dry run.

Shows normally live in **Lumora** in your home folder. To find them,
open Finder, choose **Go → Home**, then **Lumora**. To use another folder,
enter its full path on the start page and choose **Change folder**.
Settings and imported types live separately. In Finder, choose
**Go → Go to Folder** and enter `~/.lumora`.

## Check output before a performance

Allow local network access when macOS asks. On Macs with a **Local Network** list, find it under **System Settings
→ Privacy & Security** and turn on Lumora. macOS may ask again after an update.

Choose **Not sending** on the top line. Select the card connected to the
lighting network. Check each group of lamps by its universe number and
destination. Choose **Review output**, check the addresses, then **Start
sending** only when the stage is ready. Confirm the top line says **Sending**
with the correct address. To stop, choose **Sending → Review stop → Stop
sending** and check for **Not sending**.

If you quit while sending, choose **Stop output** to end the stream.
**Keep sending** leaves the engine running without the desk. A new desk
will start dry and cannot take over that output. If you chose this by
mistake, ask the operator to stop the previous engine with
`lumora-play --stop-engine`. Closing a browser tab never stops output.

## Update or remove

When offered, choose **Yes** to let Lumora check for new versions. Lumora checks
at most once a day. Choose **Turn off** on the start page to stop checks.
Leaving the first question unanswered keeps checks off. Lumora only announces releases.
Back up your shows, quit, install the new disk image as above and replace
the old app. Open a copy of a show and check it before a performance.
The update feature keeps a file ending in `.before-` and the new version
number beside an older show when you first save over it.

To remove Lumora, quit it and drag the app from Applications to the Trash.
Your shows and settings stay on the Mac.

## Get help

Use **Show the log** in the menu bar. Send the maintainer the Lumora version,
your Mac chip and macOS version, what you clicked, what you expected and
the exact error. Include only relevant log lines after checking for private
details. Never send passwords, keys, or the entire settings folder.

## What has been tried

On an Apple silicon Mac running macOS 26.6.2, a locally built image was
mounted, copied out and ejected. The copy started with an empty home, ran
a dry cue and a plugin, read video and reopened the saved show. The browser
tests covered keyboard use, dropped files, recovery, and starting and
stopping output with the mouse and keyboard on the Mac's loopback
address (127.0.0.1). Public download,
first-open warnings on a different Mac, macOS 14, manual menu use, local
network permissions, real lights, Apple notarization and an actual upgrade
from a published version still need a check against the merged release.
