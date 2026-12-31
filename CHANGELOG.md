# Changelog

Notable changes in each release. The app's What's new page is built from this file.

## 0.3.3

### Changed

- Discord, 720p and vertical copies, and trims that make the video again, are made on the graphics card: 3 to 4 times faster on the NVIDIA card this was tested with, and with far less work for the processor. If the card can't, they're made as before.
- While a game is open, copies are made the slower way as before, so they don't make the game stutter.

### Fixed

- Cancelling a copy, trim or montage while the PC is busy no longer crashes the app.
- Cancel also works while the last part of a copy or montage is being written.

## 0.3.2

### Changed

- The Clips page shows its pictures right away when you reopen the window: they're kept on this PC instead of being made from the videos each time. They take at most 100 MB, and each goes when its clip is deleted, renamed or archived in the app, or after 30 days without use.
- Clip pictures that aren't there yet are made on the graphics card for clips above 720p at 30 fps, which is quicker and takes far less of the processor. If the card can't, they're made as before.
- Pictures of clips with unusual color settings now have the right colors.

### Fixed

- The Discord copies at 30 fps really have 30 frames a second. They came out at about 40 from a 60 fps clip, which could make the copy too big for its limit or take a second try. 720p and vertical copies of 120 and 144 fps clips keep to 60.
- Copies, montages and trims that change the sound no longer fail on some clips with two or more sound tracks.

## 0.3.1

### New

- The Minimalist theme has a new look: warm graphite or paper colors, Windows' own typeface and thin-line icons, so your clips carry the color. Retro looks the same as before.
- A bar across the top always shows the Instant replay switch, what's being kept and Save clip with its key.
- The sidebar can be closed for more room, with the button at the top left or Ctrl+B. The app remembers it. While it's closed, Clips and Settings are menus in the top bar.
- A button in the top bar switches between light and dark.
- Trim and Share show on a clip's picture when you point at it or reach it with Tab.
- Sound settings stay with your device. When a mixer, headset or mic drops out and comes back, also on another USB port where Windows takes it for a new one, its channels go back on their tracks by themselves, without losing the replay so far. A popup says when a device you record disconnects, when it's back, and when only some of its channels are.
- A mic is only turned on that way when it's surely the same one and you didn't turn it off last. Otherwise Audio offers the setup it had, with one click, and says so when that turns a mic on. A mic you turned off is off on every USB port.
- The same offer is there for a device that came back as a new one before this version and that you set up again.
- When you make another device Windows' default one, the recorder checks right away that no sound is recorded twice, without a restart.
- A sound device with a setup that isn't connected stays listed on Audio, marked not connected, and the list refreshes by itself.
- A popup says when you're in a game and instant replay is off, with the key that turns it on, or that the recorder isn't running. Once per game, and not when you turned it off during that game and haven't turned it on again since. Remind me in a game when instant replay is off in General turns it off.
- After the PC slept or hibernated, instant replay starts over by itself once the PC is awake, so a clip never holds the time it slept. The recorder isn't restarted for it unless that's needed, replay you turned off or that was paused stays so, and a full recording goes on.
- A trim, share copy, GIF and upload can be cancelled while it's running, beside its progress, like a montage. What was made so far is removed, and the clip and earlier copies stay as they are. An upload can be cancelled until all of it is sent; after that its link is kept as usual.
- When a saved clip of 15 seconds or more is black from start to end, a popup says so, and Video says the likely reason and what to try until a clip has a picture again. A dark game, a loading screen with anything on it, a menu or a still desktop doesn't count.

### Changed

- Clips: your newest clip leads the page with its whole picture, and the rest follow by day.
- An open clip shows the video as big as fits, with the timeline under it. Trimming has its own panel on the right, so Save stays on screen.
- When a trim, copy or drag out of an open clip doesn't work, the reason shows there, not only back on Clips. (In Retro, a failed copy or drag shows there only while a trim is open.)
- Settings are rows in groups, with the name on the left and the control on the right: switches for on and off, a row of choices for short lists and a dropdown for long ones. Nothing was removed, and your settings stay as they are.
- On Video, the quality choices are in a dropdown that says what each one makes. On Audio, so are the ways to save sound, and Refresh devices is at the bottom of the page.
- On Help, Restart recorder is beside how recording is going.
- Setup and the app's dialogs match the new look, with more room around their text.
- Switches, choices and keys now tell screen readers what they are and whether they're on, and text boxes, numbers and sliders in the settings say what they're for.
- The cleanup and archive rules turn on or off with a click on their name too.

### Fixed

- Stars, tags, notes and share links are never replaced by an empty or older copy because another program held their file for a moment. While one can't be read, the app says so, changes nothing, tries again by itself and holds auto-cleanup. One that couldn't be saved is saved again a few seconds later, or as the app closes, or at the next start.
- When a stars, tags, notes or share links file is damaged, its backup is used and the app says so. With no backup, it says that. The damaged file is kept beside it. If your stars came from a backup, auto-cleanup waits until you star or unstar a clip or choose Go on with these stars in General > Storage, also after a restart.
- If the link of a clip you just uploaded can't be saved on this PC yet, the app keeps it, also after a restart, tries again until it's saved, and gives you the address that deletes the upload in case that never works. Before, it could be lost without a word. Nothing is uploaded while the share links can't be read.
- A new share link no longer replaces an older one filed under the same name, like a deleted clip's. The older one is listed with the share links of deleted clips in General.
- Starring a clip while another program holds the file no longer makes the window stand still for a second.
- When you change the clips folder while the share links can't be read, they follow to the new folder once they can.
- A clip you star, tag or note just as the app finds a renamed clip in its place keeps what you gave it.
- Deleting a clip's share link no longer says it worked when the link wasn't found.
- Auto-cleanup stops when the Recycle Bin is full, so Windows never deletes older things in it for good to make room for your clips. It goes on by itself once there's room, also when the bin fills up just as a clip is moved, and its preview says so when there's more to remove than the bin takes.
- Auto-cleanup and the archive go by when a clip came into the clips folder, not only by its own date, so an old video you copy in isn't taken right away.
- A clip that auto-cleanup removed and you restored from the Recycle Bin stays, also after a restart. It isn't taken again and doesn't count toward the size.
- Auto-cleanup and the archive wait an hour after the PC's clock is changed, so there's time to set a wrong date right before it makes every clip look old. The wait goes on after a restart, and it also starts when the clock went back, or on by more than 8 days, since the app last ran. General > Storage says so.
- The archive removes a clip from the clips folder only once its copy is written to the archive's disk and checked, so a power cut or a drive that drops can't lose it. Evening out a clip's sound checks its new copy the same way before it replaces the clip.
- When the archive's drive or NAS drops or fills up partway, the clips still to go wait, and the archive goes on by itself once it's back or has room. Before, they were left alone until the next start. The same goes for an archive folder the app can't write in. If it's only one game's folder there, the other games' clips still go. General > Storage says when the drive is full or can't be written to.
- The archive never replaces a file that gets the same name while a clip is on its way there: the clip takes the next free name.
- With Pause instant replay when no game is open turned on, replay comes back when a game opens even while the app's window is minimized, while replay is just pausing or after a pause that failed. It could stay off for the whole game. Replay you turned off yourself is no longer taken for paused.
- A game that opens while the recorder is restarting gets its instant replay, and the key that turns replay on and off works both ways meanwhile: the app remembers what you want and does it as soon as the recorder is back.
- Changing the clips folder to one with other OBS recordings in it no longer renames, moves or announces them as your clips. The same goes for another OBS that records into the clips folder. The app now only picks up files its own recorder says it wrote.
- A clip still being saved when you change the clips folder is named as usual in the old folder, and Clip not saved no longer shows for it.
- The Recording popup, the red tray icon and the status now show only once the recorder says a full recording has started. When one doesn't start, or stops by itself (a full drive, say), a popup says so, with the recorder's reason if it gives one, and the next press of the key starts a new one. When stopping one gets no answer and it's still running, the next press stops it.
- The tray icon and menu, display changes, exports and keys now also keep working while the window is minimized, and a playing clip pauses.
- A display change that waits for a game or a full recording to end is no longer forgotten.
- A clip saved while Windows' firewall prompt is in front no longer makes a game called Windows Security (on an English Windows). It goes to Desktop, like other clips with no game in front.

## 0.2.4

### Fixed

- Pressing the save key again after Clip not saved no longer shows Clip not saved a second time when the new clip was saved right away.
- When the clip length you picked doesn't fit in the memory the replay may use, Clip not saved and Save again now count the time left from the shorter length the recorder keeps, so they no longer offer a moment that's already gone.
- A trim, share copy, GIF, montage or centered sound can no longer write over a clip you renamed to a name ending in RV-EXPORT or RV-CENTERING in capitals. Those names are now refused however they're written, and clips that already have one still show.

## 0.2.3

### Changed

- Saving a clip shows Saving clip... with the game as soon as the app sees the click or the save key, until Clip saved replaces it.
- When a clip isn't saved, the popup says so, to press the save key again and about how long the moment stays in the replay, and the status box and the tray menu offer Save again until then. The app never asks the recorder to save again by itself, so one press never makes two clips. If instant replay stopped or started over since the press, nothing is offered and the app says the moment is no longer in the replay. If the recorder restarted or stopped answering, it says the moment may no longer be there.
- On a slow drive the app says once how long clips take to save there.
- Keybinds says when a new key takes effect, and why a key it can't use was skipped.
- The tray menu has Open last clip's folder.
- New clips are named after the game and the time, like VALORANT 2026-11-21 17-53-32, without the word Replay. Clips you already have keep their names.
- At start the app clears what its own cut-short work left behind: a half-done OBS download or update, the Visual C++ installer's folder, half-written settings files and covers, and, to the Recycle Bin, a half-done archive copy, centered copy or export. It only removes files it can tell it made, and never touches your clips, recordings, screenshots or named exports. A centered copy left by an older version still shows as a clip, for you to keep or delete.

### Fixed

- A clip that takes longer than 10 seconds to write, as on a slow hard drive, no longer shows Clip not saved before it's saved. One the recorder is still writing 2 minutes after the press shows Clip not saved.
- Clip not saved no longer quotes unrelated lines from the OBS log, like game capture's hook updater. It only quotes a line about the save, or none.
- Pressing the save key while the recorder is starting or not running now shows a popup saying the clip wasn't saved and why. So does a Save clip that fails.
- A clip found after OBS missed telling the app it was saved is checked to play before it shows as saved. One that doesn't play shows Found an unfinished clip and is kept as it is.
- A trim, share copy, GIF or montage cut short by a crash or power cut no longer leaves a broken file that looks like a clip. It's made under a hidden name and only shows once it's whole. If another file took its name meanwhile, it gets the next free name. If another program holds it open, it's kept and the app says where it is and how to keep it.
- A crash while the app centers a clip's sound no longer leaves a copy that shows in your clips. The copy is made under a hidden name.
- Remove from this PC on a portable copy no longer deletes your own files called LICENSE, NOTICE, README.md, THIRD-PARTY-NOTICES.md or debug.log next to the app. Only the notices that came with this version go, to the Recycle Bin.
- Turning off Start with Windows, Remove from this PC and uninstalling also clear what Task Manager's Startup apps keeps for the app.
- The check for a newer OBS runs once a day, as meant, instead of every 6 hours.
- Pressing the save key just as instant replay comes on no longer says Instant replay is paused.

## 0.2.2

### Changed

- The sidebar, the Clips page and the settings pages have a cleaner layout, and the Retro theme now reaches every screen.
- Your games are listed under Clips in the sidebar, each with its clip count. Click one to see only its clips.
- Help, What's new and Feedback are small links at the bottom of the sidebar. Settings holds General, Keybinds, Video and Audio.
- The box at the bottom of the sidebar has a labeled Instant replay switch, how much is being kept, and a Save clip button with its key. The search box and Save clip no longer sit at the top of every page.
- In a short window the sidebar packs its rows closer, so Save clip stays in view.
- Clips is one page: chips for All games, each game with its picture and count, Starred and your tags, with the sort on the right. Clips are grouped by day: Today, Yesterday, then the date.
- Open folder moved into the ··· menu next to Montage.
- Settings rows line up: a label, the setting, then Clear or Set at the right. On Keybinds every key but Save clip can be cleared or set from the same place.
- Restore defaults moved to the bottom of each settings page.
- The explanations under settings moved into the hover text of the setting they explain. Warnings and statuses still show.
- In Retro, clip cards show PLAY and the length on the picture with a VCR-style title, each game has its own tape color, buttons and chips look like remote-control keys, and settings headings and dialog titles are tape labels.
- In Retro, the player shows PLAY or PAUSE next to the controls for a moment, with a VCR counter, and the Clip saved popup reads like a VCR display.
- Popups about a problem, like Clip not saved or Low disk space, have an amber title. In Retro they also go without the red light, so they don't read as a saved clip.
- In light Retro, the sidebar tapes no longer have a grey frame.

### Removed

- The tip boxes at the top of each page and the Show tips and explanations setting.
- The Recent clips row, the Your games cards and the Recent / All chips on the Clips page.

### Fixed

- On the days the clocks change, Yesterday now shows the right day's clips.
- Replay Vault only ever stops its own recorder, never one started by another copy of the app.
- Opening Replay Vault while another copy of it is running now says so, instead of doing nothing. Opening it while it's still closing, or restarting after an update, waits up to 30 seconds and then opens; if it's still closing by then, it says so. Opening the copy that's running through another path to it (a link, say) brings up its window.
- The app no longer closes when you delete, archive or clean up many clips in the first minutes after starting the PC.
- Changing the clips folder keeps your stars, tags, notes and share links: they follow your clips to the new folder, also when only the folder's spelling changed. If starred clips can't be found there, auto-cleanup waits and says so on General > Storage, so they're never removed by mistake.
- Auto-cleanup and the archive no longer run when the clips folder is your Videos, Pictures, Desktop, Documents, Downloads or user folder, or the top of a drive, where they would also take your own videos and pictures. General says so under the clips folder and on the Storage cards.
- A clip still being saved when you quit or change settings is finished first (up to 10 seconds), instead of being cut off.
- A full recording stays playable if the app, the recorder or the PC stops in the middle of it. It's saved as hybrid MP4, which needs OBS 30.2 or later; older copies of OBS keep plain MP4.
- Settings survive a power cut while they're being saved. If the settings file is ever damaged, your settings come back from its daily backup instead of starting over, the app says so, and the damaged file is kept.
- A full recording running when Windows shuts down, restarts or signs you out, or when you uninstall the app or a later update's installer closes it, is finished and saved first, as far as Windows gives it time, instead of being lost. Uninstalling also works when your Windows user name has an apostrophe in it.
- If your clips folder is one where auto-cleanup and the archive stay off (a whole drive kept for clips, say), Use this folder anyway on General > Storage turns them back on for that folder after you Save. Setup also warns when the clips folder you pick is one of those.
- Starred clips left behind when you changed the clips folder in an earlier version are looked for in your clips too, and auto-cleanup waits for them the same way.
- When auto-cleanup waits for starred clips it can't find, Go on without it (or them) on General > Storage lets it run again.
- A clip or recording still being written no longer shows up on the Clips page before it's done.
- A recorder that stops answering no longer freezes Save clip, the switch and your keys. After a minute it's closed and started again, once any clip it was saving is finished.
- If instant replay stops and won't turn back on, the recorder is restarted instead of giving up after three tries, and it keeps trying, further apart each time. You're told again if it fails again after coming back.
- A mic muted with its key stays muted when the recorder restarts (after a settings change, say), and the box at the bottom of the sidebar says Mic muted. Click it to unmute. The mic starts unmuted each time you open the app.
- A clip saved with the save key that never shows up now gets a Clip not saved popup, the same as with the Save clip button, and a missing clips folder is made again for the next press. Pressing the save key while instant replay is off says Instant replay is paused instead of doing nothing.
- Auto-cleanup never pops up Windows' "permanently delete?" question in the middle of a game. A clip the Recycle Bin can't take (too big for it, or on a network or removable drive) is left alone and the log says why, and a clip you star while cleanup is running is kept.
- Share links no longer get lost. A clip renamed or archived while it uploads keeps its link. Moving clips with a link to the Recycle Bin asks whether to delete their links too (on by default), and auto-cleanup deletes the link of a clip it removes. Links of clips deleted some other way are listed on General > Sharing, with Delete all.
- Clips always show the whole screen or game, scaled to fit with bars at the edges if its shape differs (a 4:3 game on a widescreen monitor, say), instead of being cut off or filling only part of the clip. When you change the resolution, plug in or unplug the monitor you record, or turn HDR on or off, the recorder restarts to match within a minute, but never during a full recording or while a game is in front.
- Sound is no longer doubled when the headset or mic you picked is also your Windows default and Default playback device or Default microphone is ticked too: it's recorded once, on the tracks of both. Use recommended settings no longer ticks Default playback device when you already record another playback device.
- A key changed on the Keybinds page takes effect when you Save, like every other setting. Before, it worked at once and then went back to the old key without telling you if you didn't Save.
- A key another program holds no longer wakes the app every 3 seconds for as long as it runs. It's tried less and less often, up to once a minute, and again soon after you open the window.
- Downloading a new version can be cancelled with the Cancel button under its progress bar. A download that gets nothing for a minute stops and says so, instead of keeping the popup up for as long as an hour, and a slow one that keeps coming is no longer cut off. The OBS download in setup also stops after a minute without data.
- Start with Windows shows as off, with "Turned off in Task Manager" next to it, when it was turned off in Task Manager's Startup apps. Ticking it turns it back on there too, so the app really starts with Windows.
- Opening General no longer shows Unsaved changes by itself when the clip length is longer than fits at your video settings. Save shortens it to what fits, and the recorder keeps only as long as fits either way.
- A star, tag or note set while the archive or auto-cleanup is moving clips is no longer lost, and a clip moved by both the archive and the window keeps its star, tags and note.
- The window no longer freezes every few seconds while it looks for starred, tagged or noted clips renamed outside the app, with clips on a NAS or a disk that's asleep. Opening a clip there now says Opening... and waits for the file without freezing the window.
- A clip given the name of one you deleted or renamed no longer shows that clip's thumbnail or length, and a renamed clip no longer comes back under its old name for a moment.
- The Clips page stays smooth with a big library or many starred clips: only the clips in view are drawn, their thumbnails are made first, ones scrolled past are skipped, and hover previews no longer wait behind a queue of thumbnails. Thumbnails not seen for a while are let go, so a long scroll doesn't keep adding to the memory used.
- Stopping a full recording no longer leaves the app showing Recording when the recorder is slow to switch back. A recording that fails to start no longer sends your clips to the Recordings folder.
- Turning instant replay on when the recorder already has it on (or off when it's off) no longer shows an error, and the app keeps it the way you set it.
- A clip saved while the recorder was reconnecting now gets its popup and is sorted like any other, instead of being left unnamed in the clips folder, and no longer gets a Clip not saved popup when it did land.
- Pause instant replay when no game is open no longer pauses a game played in a window. A window as big as the screen bar the taskbar counts as a game, and so does any window you saved a clip or screenshot from in the last hour it was in front. Instant replay you turn off yourself, after it was paused, now stays off when a game opens.
- A montage of clips with different shapes (a 4:3 or ultrawide clip next to a 16:9 one) keeps each clip's shape, with black bars at the edges, instead of stretching it.
- Trimming a .mkv or .mov clip works: subtitles and other extra tracks are left out, a clip whose sound or video can't be copied into an MP4 is re-encoded instead (with track 1's sound), and the track volume sliders of a .mkv control the right tracks.
- The window no longer opens off-screen after the monitor it was on is unplugged while the app is in the tray: it comes up in the middle of the screen you're on, no bigger than that screen. Its saved size also stays right when the screen's scaling changes.
- Auto-cleanup leaves a clip alone, and the log says why, when it can't be sure the clip's drive has a Recycle Bin (a SUBST or other virtual drive, say, or a folder that's a link or junction to a NAS or another drive), so it never deletes one for good there.
- Auto-cleanup and the archive also stay off when the clips folder only leads to your Videos or another of your own folders, through a link, a SUBST or mapped drive, a short name or "..", and Use this folder anyway counts for that same folder however it's written.
- While the clips folder can't be reached (a NAS asleep, a drive unplugged), General > Sharing no longer offers the share links of its clips for deleting as if the clips were gone.
- Stars, tags, notes and share links also follow a clips folder changed outside the app (a settings file edited or restored from its backup, say), so auto-cleanup never takes a starred clip because of it.
- Pressing the show / hide key while you set a key on Keybinds no longer freezes the app for 2 seconds and says "The hotkey listener didn't answer."
- While NVIDIA's overlay is on, Keybinds warns when one of your keys is also one of its shortcuts, and names it, even when the key works in Replay Vault, since NVIDIA reacts to it too.

## 0.2.1

### Changed

- Evening out sound that's louder on one side is now an experimental option on the Audio page, off to start with. Clips are kept exactly as recorded unless you turn it on.
- Esc no longer hides the window. It still closes menus and dialogs and lets go of picked clips. The X or the show/hide key hides it.
- Deleting a clip with Del or Move to Recycle Bin now asks first, the same as for several clips. The question says how many clips and how much space they take. Ctrl+click or Shift+click picks several, Ctrl+A picks all.

### Fixed

- After the recorder restarts (saving settings, for example), typing goes to the window you were in again, instead of to the hidden recorder until you clicked something.
- Clicking a clip's name or the line under it now picks the clip, so Del asks to delete it. Before, that click only selected the text.
- Del now works on a clip picked in Recent clips too, not only in All clips.
- A full recording is finished and saved properly when you quit, remove the app or change settings, instead of being cut off and unplayable.
- Encoder effort Balanced and Max FPS now really lighten the NVIDIA encoder on current OBS versions.
- Clip sound follows you when you switch or unplug headphones, instead of going silent until the clip is reopened.
- Trimming or exporting a .mkv or .mov clip works: the copy is saved as an .mp4.
- The Clip saved popup is the right size on screens set to 150% or 200% scaling.
- The status at the bottom of the sidebar no longer runs off the window when Version X is out or Key clash shows.
- Opening the app again while it's running brings up its window, even with File Explorer open on its folder.
- GIFs of clips under 15 fps play at the right speed.
- A trim or GIF that finishes after you leave the trim screen says it was saved and shows up in your clips.
- Renaming a clip to the name of one you deleted outside the app no longer gives it the old clip's star, tags or note.
- If the private OBS folder moves, the firewall rule follows it, so other devices stay blocked.
- The support zip hides your user name, email addresses and link details, the same way feedback does.
- Portable updates check the download again right before putting it in place.
- The window no longer stutters every few seconds with a big clips folder or one on a NAS: the folder is read in the background.
- Setting a key no longer catches Alt+Tab or a key pressed in another window: switching away cancels it, and your other keys work again at once.
- After Ctrl+clicking clips, Enter and F2 act on the one that's highlighted, and Del asks about the clips picked.
- A send that fails on the Feedback page doesn't count toward the 2 a day, and it always includes the latest log lines.
- With no internet, the Clips page no longer asks Steam for game covers over and over (once every 10 minutes).
- A clip that couldn't be moved to the Recycle Bin (open in another app) stays in your picks and the montage.
- Export for sharing works on clips with no sound.
- After saving a trim, the clip plays with its usual sound again instead of the trim's track volumes.
- A playing clip pauses whenever the window hides (the X, the tray icon), not only with the show/hide key.
- If you turned instant replay off (or it paused with no game open), it stays off when the recorder restarts or you save settings.
- A recorder that can't start (its drive unplugged) is retried every 20 seconds instead of every 2, and Remove from this PC no longer starts it again.
- Settings and share links are saved so a crash can't leave the file half written.
- Post to Discord uses the saved webhook, not one typed on General but not saved.
- When a clip's sound was louder on one side and your mic was on the same track, evening it out also pushed your voice to one side. With the option on, your voice now stays in the middle.
- Stars, tags and notes are saved so that a crash or a full disk can't leave the file half written, and yesterday's copy is kept to fall back on.
- The covers folder no longer fills with a small file for every window you had open. Those files are cleaned up when the app starts.

## 0.2.0

### New

- The tray menu has Count last window as a game: for a game in a window that isn't full screen, so Pause instant replay when no game is open keeps recording while you play it.
- After an update, the app opens on What's new once, so you can see what changed.
- A key another program has taken shows in the sidebar (Key clash), wherever you are in the app. Click it for Keybinds, which says who has it.
- The app reopens maximized if you left it maximized.
- Drag out in the player and while trimming: drag it into Discord, a browser or a folder, or click it to copy the clip.
- If instant replay stops by itself (the recorder closed or OBS turned it off), the app tells you and turns it back on, up to 3 tries, then says why if it can't. A clip that didn't save says so too.
- Every saved clip is checked: if the file is empty, can't be opened, is missing sound tracks or has no sound at all, a popup says so.
- A key NVIDIA's overlay holds can still be a Replay Vault key: both apps react to it.
- Keybinds has a Graphics card overlay switch: turn off NVIDIA's overlay (so its own Instant Replay doesn't save a second clip on Alt+F10), or AMD Software's Instant Replay and hotkeys (untested). NVIDIA's overlay comes back on whenever the app closes; Remove from this PC puts both back.
- General's settings are split into tabs: Clips, Storage, Appearance, Startup, Sharing and Backup.

### Changed

- Laptops and PCs with graphics built into the processor get lighter recommended settings: 30 fps instead of 60, since the game and the recorder share one small chip. Built-in AMD graphics are now recognized as built in (they used to count as a gaming card). Only setup's recommendation and the quality choices change; settings you already have stay.
- The replay never takes more than a quarter of the PC's RAM. A long replay at high quality that needs more keeps its newest part, and the Video page says how much of it fits. The replay length choices under General stop at the longest that fits on your PC at your video settings.
- The grey explanations under settings show only while Show tips and explanations is on (General, Appearance).
- Show in folder keeps the app open behind File Explorer instead of closing it.
- New installs record your Windows default microphone on track 1 along with game and PC sound. Settings you already have stay.
- Clips have even sound on both sides, whatever your own balance is. If a saved clip comes out louder on one side all the way through (a balance setting in Windows or another app), its quiet side is raised to match, so it plays centered for whoever you share it with. It stays stereo. Mics are recorded in mono, since a voice is one channel and some audio interfaces put it on the left only.
- Clip length choices are 1:00, 2:00, 3:00 and 5:00 (Custom still goes from 0:10 to 20:00). New installs start at 3:00. Your current length stays.
- The save key is called Save clip on Keybinds and in setup.
- Clips recorded at a shape other than 16:9 (ultrawide, 4:3, tall) play and trim in a player shaped like the clip, and their thumbnails keep their shape instead of being stretched.
- The recorder's copy of OBS takes about 80 MB less disk: its debug files, which OBS never loads, are left out.
- The popup for a new version waits until the PC has had a minute without keyboard or mouse input, so it can't open over a game in a window or while you're typing.
- Lighter on low-end PCs: checking and centering a saved clip's sound runs at background priority (one pass over the sound instead of up to three), and the start-up check for built-in graphics only runs where it's needed.

### Removed

- The Save the last 0:30 and Save the last 1:00 keys. Save clip and a shorter clip length do the same job.

### Fixed

- Starting with Windows could crash the app, or stop instant replay, when it opened within a minute of the PC turning on.
- A key pressed while you set a new key on Keybinds no longer also does what it's set to.
- Updated the app's libraries to their latest fixes.

## 0.1.3

### New

- Updates install from inside the app on every copy. The portable version used to send you to GitHub; now Update now downloads the new version, checks it, swaps it in and reopens. Settings, notes, tags and clips stay; the old program files are deleted, not left in the Recycle Bin.
- A new version now comes to you: when one is out, the app opens from the tray with Update now and Update later, never over a game or a recording. Update later asks again the next day.
- Drag a clip's picture out of the app into Discord, a browser or a folder to share or copy it. Dragging one of several picked clips takes them all.
- The tray menu has Play last clip and Copy last clip (pastes into Discord or a folder as the file).
- Pause instant replay when no game is open (General, off by default): after 2 minutes with no game in front, replay stops, and it starts again when a game is in front. A game is anything full screen or a window you've saved clips from before; the game itself is never touched. Replay you turned off yourself stays off.
- The app opens where you left it: same size, same place and the same page. If that screen is gone, it opens in the middle as before.

### Fixed

- Updates clean up after themselves for good: an old copy of OBS that was still in use during an update is deleted at the next start, and an app update clears the old debug.log. Nothing from an update goes to the Recycle Bin.

## 0.1.2

### Changed

- Keybinds now finds keys another program or Windows already uses, on its own, and says who (NVIDIA's and AMD's shortcuts by name) and what happens when you press it. You can still pick a key that clashes.
- Picking a key that another action has moves it to the new one instead of refusing. The save key's key stays put.

### Fixed

- Pressing Esc while setting a key cancels it without hiding the app.
- Remove from this PC also deletes the small debug.log that could keep the app's folder from going away, and a portable copy deletes its README too.

## 0.1.1

### Changed

- Setup has one Browse instead of two: picking where the recorder goes puts it in Replay Vault OBS and your clips beside it in Replay Vault Clips. The clips folder can still be moved under General.
- Remove from this PC now uninstalls the app too, with its shortcuts, and clears everything it kept (private OBS, a waiting update, settings). Only your clips stay.
- Custom sound: track 1 isn't locked any more, so a device whose sound is already in another (like a GoXLR's stream mix) can stay off it and nothing is heard twice. Custom no longer has a separate Discord voice chat row, since Discord is already in the game and PC sound; "Game, mic and chat separate" still gives it a track of its own.

### New

- The app has its own icon, the Replay Vault cassette, in the taskbar, Start menu and on the desktop shortcut.

## 0.1.0

### New

- Instant replay from 10 seconds to 20 minutes, saved with one key, plus keys for the last 30 or 60 seconds.
- Full recording and screenshots on their own keys.
- Desktop or game capture. Desktop is the default and is safe with anti-cheat.
- Audio tracks set up like OBS: each sound on the tracks you pick, more than one microphone, a mic mute key and noise suppression.
- Clips page with a folder per game, Steam covers, search, stars and tags, hover to scrub and a built-in player.
- Trim with a waveform and a volume slider per track, so you can drop your mic or the game from a clip.
- Export for Discord, 720p or vertical 9:16, GIFs and a montage maker.
- Post to Discord through your own webhook, or upload for a share link you can delete later.
- Auto-cleanup by size or age, and an archive drive for old clips.
- Send feedback from the app, and this What's new page.
- Installer and portable zip.
- Default keys stay clear of NVIDIA's and AMD's own shortcuts, and if one of them holds a key you pick, Keybinds says which shortcut uses it.
- Tells you when a new version is out and installs it with one click (Install now), after checking the download against its published checksum. You can turn the daily check off under General, or check any time with Check for updates.

Recording is tested on NVIDIA. AMD, Intel and CPU recording are untested.
