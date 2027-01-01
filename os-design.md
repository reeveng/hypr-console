# What people use computers for

A traveler needs to show a boarding pass at the gate even if the airport
Wi-Fi drops. Follow that task from [online check-in (TRIP-13)](#maps-transport-and-travel)
through [saving the attachment (MAIL-09)](#email) or
[opening a PDF (WEBFILE-13)](#downloads-and-documents) to
[showing the code offline (TRIP-14)](#maps-transport-and-travel).

## How to read the catalog

- **ID** gives each task a reference that can stay with it as the list grows.
- **Basic** covers ordinary use, including setup, accessibility and recovery.
  **Advanced** covers extra control, specialist equipment or administration.
  These are editorial groupings. Frequency and importance vary by person.
- **Applies to** names the main parts involved. An app can be native or web
  based. Some tasks depend on a particular device, provider, region or account.
  A task can matter even if a third party supplies the entire application.
- **Verification** is deliberately empty. No row implies support, a missing
  feature or a test result. A future review can record a result and link to
  evidence for a particular device, version and provider.

This is an inventory of needs, open to additions. Inclusion makes no commitment
to ship a feature or put it in the kernel. The [machine model](os_design.md#non-goals)
sets the architectural scope. The [kernel security laws](os_design.md#kernel-security-laws)
and [service guarantees](os_contracts.md#guarantees-for-every-transition)
apply when designing a transition. Applications and services own content
formats, codecs and protocol policy.

## Evidence of everyday use

- In May 2025, WhatsApp reached 36.1 million UK online adults on an average
  day and Facebook Messenger reached 11.4 million. See
  [Ofcom, Online Nation 2025, figure 28](https://www.ofcom.org.uk/siteassets/resources/documents/research-and-data/online-research/online-nation/2025/online-nations-report-2025.pdf?v=409837#page=41).
- About half of US adults reported daily use of YouTube and a similar share
  reported daily use of Facebook in [Pew Research Center's 2025 survey](https://www.pewresearch.org/internet/2025/11/20/americans-social-media-use-2025/).
- In the EU in 2025, 88% of internet users used instant messaging, 87% used
  email and 81% made voice or video calls. Shopping research, banking, news
  and health information were also widespread. [Eurostat's activity figures](https://ec.europa.eu/eurostat/en/web/interactive-publications/digitalisation-2026)
  cover a three-month window, so they cannot establish daily frequency.

These studies measure broad activities or audiences. The guides linked in
each section supply examples of individual controls and workflows. The list
also includes practical follow-up needs such as recovering a draft or
withdrawing access. The studies do not count daily users of each row.

## Find a task

**[Operating system and hardware](#operating-system-and-hardware)**

[Setup and migration](#setup-and-migration) ·
[Starting the machine](#starting-the-machine) ·
[Accounts and sign-in](#accounts-and-sign-in) ·
[Launching and finding things](#launching-and-finding-things) ·
[Windows and workspaces](#windows-and-workspaces) ·
[Settings and notifications](#settings-and-notifications) ·
[Keyboard and text entry](#keyboard-and-text-entry) ·
[Touch and pointing devices](#touch-and-pointing-devices) ·
[Accessibility across the system](#accessibility-across-the-system) ·
[Displays and docking](#displays-and-docking) ·
[Sound and capture](#sound-and-capture) ·
[Battery and power states](#battery-and-power-states) ·
[Peripherals and removable devices](#peripherals-and-removable-devices) ·
[Printing and scanning](#printing-and-scanning)

**[Files, software and maintenance](#files-software-and-maintenance)**

[Browsing and organizing files](#browsing-and-organizing-files) ·
[Saving and transferring files](#saving-and-transferring-files) ·
[Storage and volumes](#storage-and-volumes) ·
[Installing and managing apps](#installing-and-managing-apps) ·
[Working across apps](#working-across-apps) ·
[Privacy and protection](#privacy-and-protection) ·
[Online accounts and recovery](#online-accounts-and-recovery) ·
[Families and shared devices](#families-and-shared-devices) ·
[Updates and recovery](#updates-and-recovery) ·
[Troubleshooting and support](#troubleshooting-and-support)

**[Web browser](#web-browser)**

[Navigation and search](#navigation-and-search) ·
[Tabs and sessions](#tabs-and-sessions) ·
[History and saved pages](#history-and-saved-pages) ·
[Reading and accessibility](#reading-and-accessibility) ·
[Forms and authentication](#forms-and-authentication) ·
[Downloads and documents](#downloads-and-documents) ·
[Web audio, video and games](#web-audio-video-and-games) ·
[Site control and privacy](#site-control-and-privacy) ·
[Browser setup and extensions](#browser-setup-and-extensions) ·
[Web apps and interoperability](#web-apps-and-interoperability) ·
[Browser developer tools](#browser-developer-tools)

**[Communication with people](#communication-with-people)**

[Contacts and identity](#contacts-and-identity) ·
[Phone calls and carrier messaging](#phone-calls-and-carrier-messaging) ·
[Email](#email) ·
[Instant messaging](#instant-messaging) ·
[Groups and communities](#groups-and-communities) ·
[Internet calls and meetings](#internet-calls-and-meetings) ·
[Calendars and coordination](#calendars-and-coordination) ·
[Social networks and publishing](#social-networks-and-publishing)

**[Networks and other devices](#networks-and-other-devices)**

[Getting online](#getting-online) ·
[Mobile data and sharing](#mobile-data-and-sharing) ·
[Network configuration and diagnosis](#network-configuration-and-diagnosis) ·
[Bluetooth and nearby exchange](#bluetooth-and-nearby-exchange) ·
[Network files and links](#network-files-and-links) ·
[Synchronization and offline use](#synchronization-and-offline-use) ·
[Continuity across devices](#continuity-across-devices) ·
[Remote access and assistance](#remote-access-and-assistance) ·
[Work on another computer](#work-on-another-computer) ·
[Automated exchanges](#automated-exchanges) ·
[Connected spaces and appliances](#connected-spaces-and-appliances)

**[Everyday applications and creative work](#everyday-applications-and-creative-work)**

[Personal organization and utilities](#personal-organization-and-utilities) ·
[Writing and paperwork](#writing-and-paperwork) ·
[Spreadsheets and records](#spreadsheets-and-records) ·
[Presentations and shared work](#presentations-and-shared-work) ·
[Photography and pictures](#photography-and-pictures) ·
[Music, video and reading](#music-video-and-reading) ·
[Drawing, audio and video production](#drawing-audio-and-video-production) ·
[Gaming and handheld use](#gaming-and-handheld-use)

**[Life online](#life-online)**

[Finding information](#finding-information) ·
[Shopping and deliveries](#shopping-and-deliveries) ·
[Banking, payments and wallets](#banking-payments-and-wallets) ·
[Maps, transport and travel](#maps-transport-and-travel) ·
[Public services and identity](#public-services-and-identity) ·
[Health and caregiving](#health-and-caregiving) ·
[School and learning](#school-and-learning) ·
[Jobs and workplace services](#jobs-and-workplace-services)

**[Development and administration](#development-and-administration)**

[Command line and automation](#command-line-and-automation) ·
[Software development](#software-development) ·
[Virtual machines and hosted services](#virtual-machines-and-hosted-services) ·
[Managed computers](#managed-computers)

## Operating system and hardware

Desktop tasks draw on [GNOME Help](https://help.gnome.org/gnome-help/),
[Windows settings](https://support.microsoft.com/en-us/accessibility/windows/understand-and-explore-windows-settings)
and the [Mac User Guide](https://support.apple.com/guide/mac-help/welcome/mac).
[Android Help](https://support.google.com/android/?hl=en) and the
[iPhone User Guide](https://support.apple.com/guide/iphone/welcome/ios) add mobile use.

### Setup and migration

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SET-01 | Basic | Start a new device and choose a language, region and keyboard | OS setup | |
| SET-02 | Basic | Enable speech, magnification or switch input before the first prompt | OS setup, accessibility | |
| SET-03 | Basic | Connect to a network or finish setup offline | OS setup, network | |
| SET-04 | Basic | Create a local account and choose how to unlock it | OS setup, accounts | |
| SET-05 | Basic | Sign in to an optional online account and choose what to sync | OS setup, account provider | |
| SET-06 | Basic | Review location, diagnostics and personalization choices individually | OS setup | |
| SET-07 | Basic | Move files, preferences and accounts from an old device | Migration service, old device | |
| SET-08 | Basic | See which apps, purchases and data could not be transferred | Migration service, app store | |
| SET-09 | Basic | Resume an interrupted migration without duplicating photos | Migration service, storage | |
| SET-10 | Basic | Set the device name shown to other computers | OS settings, discovery | |
| SET-11 | Advanced | Install from removable media and identify the target disk before erasing it | Installer, storage | |
| SET-12 | Advanced | Keep another system on a separate partition and choose which one boots | Installer, boot manager | |
| SET-13 | Advanced | Enroll a school or work device using an organization profile | OS setup, device management | |

### Starting the machine

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| BOOT-01 | Basic | Start the device with its power button and tell when it is ready | Device firmware, OS startup | |
| BOOT-02 | Basic | Tell a depleted battery from a startup failure | Charging controller, startup display | |
| BOOT-03 | Basic | See whether startup is waiting for input, installing an update or stalled | Boot screen, OS updater | |
| BOOT-04 | Basic | Unlock an encrypted startup disk or enter its recovery key | Boot manager, storage encryption | |
| BOOT-05 | Basic | Reach sign-in and stored work without an internet connection | OS startup, local accounts | |
| BOOT-06 | Basic | Recover from an unexpected shutdown and reopen interrupted work | Session recovery, apps | |
| BOOT-07 | Advanced | Enter firmware settings or select a one-time boot device | Device firmware, boot menu | |
| BOOT-08 | Advanced | Start a temporary system from a removable drive without installing it | Boot manager, removable system | |
| BOOT-09 | Advanced | Select a previous system version after a failed startup | Boot manager, recovery | |

### Accounts and sign-in

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| ID-01 | Basic | Unlock with a password or PIN | OS accounts, lock screen | |
| ID-02 | Basic | Use a fingerprint or face and fall back to another method | OS accounts, biometric sensor | |
| ID-03 | Basic | Change a forgotten password using a recovery method set up earlier | OS accounts, recovery | |
| ID-04 | Basic | Change a known password and remove an old unlock method | OS accounts, lock screen | |
| ID-05 | Basic | Lock immediately with a button or shortcut | OS accounts, lock screen | |
| ID-06 | Basic | Lock automatically after inactivity or sleep | OS accounts, lock screen | |
| ID-07 | Basic | Check time and battery without exposing private notifications | OS accounts, lock screen | |
| ID-08 | Basic | Switch users while leaving the first person's apps open | Session manager, OS accounts | |
| ID-09 | Basic | Sign out and receive a warning about unsaved work | Session manager, apps | |
| ID-10 | Basic | Keep each household member's files and preferences separate | OS accounts, storage | |
| ID-11 | Basic | Give a visitor a temporary session and clear it on sign-out | Guest session, storage | |
| ID-12 | Basic | Remove a user and decide what happens to their files | OS accounts, storage | |
| ID-13 | Advanced | Separate work apps and data from personal ones | OS profiles, work account | |
| ID-14 | Advanced | Use a smart card or security key to sign in | OS accounts, credential service | |
| ID-15 | Advanced | Limit a shared device to one app or an approved set | OS session, kiosk policy | |

### Launching and finding things

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| START-01 | Basic | Find and open an app by name or category | Desktop, launcher | |
| START-02 | Basic | See all installed apps and recently used ones | Desktop, launcher | |
| START-03 | Basic | Pin, reorder and unpin favorite apps | Desktop, launcher | |
| START-04 | Basic | Create a shortcut to a folder, file or website | Desktop, file manager, browser | |
| START-05 | Basic | Open another window or document from a running app | Launcher, app | |
| START-06 | Basic | Return to recent documents and remove sensitive entries | Desktop, recent items | |
| START-07 | Basic | Search for files, apps and settings together | OS search, search providers | |
| START-08 | Basic | Search file contents and narrow results by date or type | OS search, file index | |
| START-09 | Basic | Exclude private folders and disable online suggestions | OS search, privacy settings | |
| START-10 | Basic | Launch with a keyboard shortcut, touch or controller | Launcher, input | |
| START-11 | Basic | Arrange home screens, folders and widgets | Home screen, widget providers | |
| START-12 | Advanced | Run a command directly from the launcher | Launcher, command runner | |
| START-13 | Advanced | Choose which apps open automatically at sign-in | Session manager, app settings | |

### Windows and workspaces

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| WIN-01 | Basic | Switch between running apps and see previews | Window manager | |
| WIN-02 | Basic | Move, resize, minimize, maximize and restore a window | Window manager | |
| WIN-03 | Basic | Close a window without losing work in another | Window manager, app | |
| WIN-04 | Basic | Show the desktop and return to the previous windows | Window manager | |
| WIN-05 | Basic | Put two documents side by side and adjust the split | Window manager | |
| WIN-06 | Basic | Enter and leave full screen with a visible way out | Window manager | |
| WIN-07 | Basic | Bring a dialog back when its parent is on a different screen | Window manager | |
| WIN-08 | Basic | Move a window to another display | Window manager | |
| WIN-09 | Basic | Recover windows when a monitor is unplugged | Window manager | |
| WIN-10 | Basic | Keep a small video or reference window on top | Window manager, media app | |
| WIN-11 | Basic | Create, rename and switch virtual desktops | Window manager | |
| WIN-12 | Basic | Move an app between workspaces | Window manager | |
| WIN-13 | Advanced | Save a window arrangement for a task and restore it after login | Window manager, session manager | |
| WIN-14 | Advanced | Tile several windows and move focus by direction | Window manager | |
| WIN-15 | Advanced | Choose which display and workspace an app opens on | Window manager | |

### Settings and notifications

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PREF-01 | Basic | Find a setting by its common name and see the current value | OS settings, desktop | |
| PREF-02 | Basic | Reach brightness, volume and radios from quick settings | OS settings, desktop | |
| PREF-03 | Basic | Customize the wallpaper, lock screen and theme | OS settings, desktop | |
| PREF-04 | Basic | Switch light and dark appearance automatically | OS settings, desktop | |
| PREF-05 | Basic | Choose a clock format, calendar, measurement system and first day of week | OS settings, desktop | |
| PREF-06 | Basic | Set time and time zone automatically or correct them manually | OS clock, time service | |
| PREF-07 | Basic | See network, privacy, battery and update indicators | Status bar, OS services | |
| PREF-08 | Basic | Read missed notifications and open the relevant conversation | Notification center, app | |
| PREF-09 | Basic | Dismiss one alert, a group or the entire history | Notification center | |
| PREF-10 | Basic | Reply or mark an item done from its notification | Notification center, app | |
| PREF-11 | Basic | Set banners, sounds, badges and previews per app | Notifications, privacy settings | |
| PREF-12 | Basic | Silence interruptions on a schedule while allowing chosen contacts and alarms | Focus settings, notifications | |
| PREF-13 | Basic | Hide private alerts when presenting or streaming | Notifications, screen sharing | |
| PREF-14 | Advanced | Switch sets of apps, alerts and appearance by activity | Focus settings, automation | |
| PREF-15 | Advanced | Choose which apps may interrupt full-screen games | Notifications, game mode | |

### Keyboard and text entry

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| INPUT-01 | Basic | Type with physical and on-screen keyboards | OS input, text controls | |
| INPUT-02 | Basic | Switch keyboard languages and layouts while writing | OS input, text controls | |
| INPUT-03 | Basic | Compose accented letters, symbols and emoji | OS input, text controls | |
| INPUT-04 | Basic | Enter Chinese, Japanese or Korean text and choose candidates | Input method, apps | |
| INPUT-05 | Basic | Write mixed right-to-left and left-to-right text | Text layout, apps | |
| INPUT-06 | Basic | Select by character, word, line or entire document | OS input, text controls | |
| INPUT-07 | Basic | Cut, copy and paste text, images and files between apps | Clipboard, apps | |
| INPUT-08 | Basic | Paste plain text without carrying formatting | Clipboard, text editor | |
| INPUT-09 | Basic | Review, pin and clear clipboard history | Clipboard service | |
| INPUT-10 | Basic | Keep passwords and temporary codes out of clipboard history | Credential service, clipboard | |
| INPUT-11 | Basic | Undo and redo edits | App editing controls | |
| INPUT-12 | Basic | Check spelling and add words to a personal dictionary | OS input, text controls | |
| INPUT-13 | Basic | Enable or disable autocorrection and word suggestions | OS input, text controls | |
| INPUT-14 | Basic | Dictate text and punctuation with a microphone | Speech service, microphone | |
| INPUT-15 | Advanced | Expand user-defined abbreviations into longer phrases | Text substitution service | |
| INPUT-16 | Advanced | Remap keys and resolve conflicting global shortcuts | OS input, shortcut settings | |
| INPUT-17 | Advanced | Install fonts and preview missing script coverage | Font manager, text layout | |

### Touch and pointing devices

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| POINTER-01 | Basic | Point, click, double-click, right-click and drag | OS input, device settings | |
| POINTER-02 | Basic | Set pointer speed, acceleration and primary button | OS input, device settings | |
| POINTER-03 | Basic | Choose scroll direction and adjust wheel behavior | OS input, device settings | |
| POINTER-04 | Basic | Tap to click and use multi-finger gestures on a trackpad | OS input, device settings | |
| POINTER-05 | Basic | Disable a touchpad while typing or while using a mouse | OS input, device settings | |
| POINTER-06 | Basic | Tap, long-press, swipe, pinch and rotate on a touchscreen | OS input, device settings | |
| POINTER-07 | Basic | Keep the active field visible above the touch keyboard | Window manager, keyboard | |
| POINTER-08 | Basic | Write or draw with a stylus and rest a palm on the screen | Pen input, drawing app | |
| POINTER-09 | Advanced | Adjust pressure curves and assign pen buttons | Pen settings, drawing app | |
| POINTER-10 | Advanced | Map a drawing tablet or touch surface to the correct monitor | OS input, device settings | |
| POINTER-11 | Advanced | Disable unwanted gestures or assign custom actions | OS input, device settings | |

### Accessibility across the system

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| ACCESS-01 | Basic | Read controls, messages and errors aloud with a screen reader | OS accessibility, apps | |
| ACCESS-02 | Basic | Navigate every control by keyboard and see where focus is | OS accessibility, apps | |
| ACCESS-03 | Basic | Enlarge text without hiding controls or truncating important values | OS accessibility, apps | |
| ACCESS-04 | Basic | Magnify part or all of a screen and follow the caret | OS accessibility, apps | |
| ACCESS-05 | Basic | Increase contrast, change colors and distinguish states without color | OS accessibility, apps | |
| ACCESS-06 | Basic | Enlarge the pointer, highlight clicks and locate the text cursor | OS accessibility, apps | |
| ACCESS-07 | Basic | Reduce motion, flashing, transparency and automatic animation | OS accessibility, apps | |
| ACCESS-08 | Basic | Hear selected text at a chosen speed and in the right language | Speech service, apps | |
| ACCESS-09 | Basic | Show captions for calls and media and adjust their appearance | Caption service, media and calls | |
| ACCESS-10 | Basic | Show sound alerts visually or through vibration | Notifications, display, haptics | |
| ACCESS-11 | Basic | Mix stereo to mono and adjust left and right balance | Audio service | |
| ACCESS-12 | Basic | Press shortcut keys one at a time and filter repeated keystrokes | Keyboard accessibility | |
| ACCESS-13 | Basic | Use the keyboard to move and click the pointer | Pointer accessibility | |
| ACCESS-14 | Basic | Control apps by voice and correct misrecognized commands | Voice control, apps | |
| ACCESS-15 | Basic | Allow more time to read prompts and respond to alerts | OS accessibility, apps | |
| ACCESS-16 | Advanced | Read and enter text on a refreshable braille display | Accessibility service, braille device | |
| ACCESS-17 | Advanced | Operate controls by scanning with one or more switches | Switch access, UI toolkit | |
| ACCESS-18 | Advanced | Select targets by eye gaze or dwelling on them | Pointer accessibility, eye tracker | |
| ACCESS-19 | Advanced | Route speech and calls to hearing devices | Audio service, hearing device | |
| ACCESS-20 | Advanced | Save different accessibility choices for different users | OS accounts, accessibility | |

### Displays and docking

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SCREEN-01 | Basic | Change brightness manually or with ambient light | Display settings, compositor | |
| SCREEN-02 | Basic | Set resolution and scale text and controls per display | Display settings, compositor | |
| SCREEN-03 | Basic | Rotate a screen and lock orientation on a handheld | Display settings, compositor | |
| SCREEN-04 | Basic | Choose a primary screen and arrange monitors to match the desk | Display settings, compositor | |
| SCREEN-05 | Basic | Mirror a presentation or extend the desktop | Display settings, compositor | |
| SCREEN-06 | Basic | Preview a display mode and revert if the picture disappears | Display settings, compositor | |
| SCREEN-07 | Basic | Reduce blue light at night on a schedule | Display settings, compositor | |
| SCREEN-08 | Basic | Reconnect a dock and restore the previous display layout | Dock, display service | |
| SCREEN-09 | Basic | Use an external display with the laptop lid closed | Display service, power settings | |
| SCREEN-10 | Advanced | Select refresh rate and variable refresh behavior | Display settings, compositor | |
| SCREEN-11 | Advanced | Enable high dynamic range and adjust ordinary content brightness | Display settings, compositor | |
| SCREEN-12 | Advanced | Calibrate color and assign a profile per display | Color management, graphics apps | |
| SCREEN-13 | Advanced | Compensate for a TV cutting off the edges of the desktop | Display settings, compositor | |
| SCREEN-14 | Advanced | Choose a graphics processor for an app | Graphics service, power settings | |

### Sound and capture

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| AV-01 | Basic | Adjust volume and mute with hardware keys or on-screen controls | OS audio, media controls | |
| AV-02 | Basic | Select speakers, headphones, HDMI or wireless output | OS audio, media controls | |
| AV-03 | Basic | Choose a microphone and test its input level | OS audio, media controls | |
| AV-04 | Basic | Set app volumes independently and silence system sounds | OS audio, media controls | |
| AV-05 | Basic | Move an ongoing call to a headset without restarting it | Audio service, calling app | |
| AV-06 | Basic | Pause or reroute audio when headphones disconnect | OS audio, media controls | |
| AV-07 | Basic | Start, pause and skip media from the lock screen or headset | OS audio, media controls | |
| AV-08 | Basic | Choose a camera and preview its image | Camera service, app | |
| AV-09 | Basic | See which app is using the camera or microphone | OS privacy indicators | |
| AV-10 | Basic | Disable camera or microphone access across apps | OS privacy, hardware controls | |
| AV-11 | Basic | Take a screenshot of a region, window or display | Screenshot tool, compositor | |
| AV-12 | Basic | Annotate, copy or save a screenshot | Screenshot tool, clipboard, files | |
| AV-13 | Basic | Record a window or screen with optional microphone and system audio | Recorder, compositor, audio | |
| AV-14 | Basic | Stop sharing or recording from a persistent indicator | OS capture controls | |
| AV-15 | Advanced | Route different apps to different outputs | OS audio, media controls | |
| AV-16 | Advanced | Set sample rate, channel layout and low-latency monitoring | Audio settings, recording app | |
| AV-17 | Advanced | Use a capture card or virtual camera as a video source | Video service, media app | |

### Battery and power states

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| POWER-01 | Basic | Check battery percentage, charging state and remaining time | Power service, OS settings | |
| POWER-02 | Basic | See which apps use the most battery | Power service, task manager | |
| POWER-03 | Basic | Receive low battery warnings with time to save work | Power service, OS settings | |
| POWER-04 | Basic | Dim or turn off an idle display independently of sleep | Power service, OS settings | |
| POWER-05 | Basic | Sleep and resume with open work intact | Power service, session manager | |
| POWER-06 | Basic | Hibernate and restore after power is removed | Power service, storage | |
| POWER-07 | Basic | Restart or shut down and see which apps need attention | Session manager, apps | |
| POWER-08 | Basic | Pick different idle settings on battery and mains power | Power service, OS settings | |
| POWER-09 | Basic | Choose quiet, power-saving, balanced or performance mode | Power service, OS settings | |
| POWER-10 | Basic | Keep the machine awake for a presentation or long transfer | Power service, requesting app | |
| POWER-11 | Basic | See why a machine will not sleep or keeps waking | Power service, OS settings | |
| POWER-12 | Basic | Check battery health and set a charging limit where supported | Battery controller, settings | |
| POWER-13 | Advanced | Choose what closing the lid and pressing the power button do | Power service, OS settings | |
| POWER-14 | Advanced | Schedule startup or wake for a planned job | Power service, hardware clock | |
| POWER-15 | Advanced | Respond to overheating or an undersized charger | Thermal service, device firmware | |
| POWER-16 | Advanced | Shut down cleanly on a backup battery warning | Power service, external battery | |

### Peripherals and removable devices

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| DEV-01 | Basic | Recognize an inserted USB device and show whether it is ready | Device manager, hardware | |
| DEV-02 | Basic | Identify an unsupported or malfunctioning accessory | Device manager, hardware | |
| DEV-03 | Basic | View model, serial number and installed driver version | Device manager, hardware | |
| DEV-04 | Basic | Connect a dock with displays, charging, input and networking | Dock, OS device services | |
| DEV-05 | Basic | Choose whether a connected phone charges or shares data | USB settings, phone | |
| DEV-06 | Basic | Import photos from a camera, phone or card | File manager, photo importer | |
| DEV-07 | Basic | Use a memory card or external drive and safely eject it | Storage service, file manager | |
| DEV-08 | Basic | Identify the app keeping a removable drive busy | Storage service, task manager | |
| DEV-09 | Basic | Read and write optical media on a compatible drive | Storage service, disc tools | |
| DEV-10 | Advanced | Manage device drivers and undo a problematic change | Driver manager, recovery | |
| DEV-11 | Advanced | Update accessory firmware and see whether it is safe to disconnect | Firmware updater, accessory | |
| DEV-12 | Advanced | Approve a high-speed external device before granting data access | OS device permissions, dock | |
| DEV-13 | Advanced | Connect instruments through serial, MIDI or specialized USB interfaces | Device service, specialist app | |

### Printing and scanning

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PRINT-01 | Basic | Discover a nearby printer or add one by address | Print service, printer | |
| PRINT-02 | Basic | Choose a default printer, paper size and orientation | Print service, printer | |
| PRINT-03 | Basic | Preview pages and print a selection or page range | App, print dialog | |
| PRINT-04 | Basic | Choose color, copies, double-sided printing and pages per sheet | Print service, printer | |
| PRINT-05 | Basic | Save the print layout as a PDF | Print dialog, file picker | |
| PRINT-06 | Basic | Inspect, pause, cancel and retry queued jobs | Print service, printer | |
| PRINT-07 | Basic | Resolve missing paper, offline or incorrect tray messages | Print service, printer | |
| PRINT-08 | Basic | Scan a page from a flatbed or feeder | Scanner service, scanning app | |
| PRINT-09 | Basic | Combine, reorder and straighten scans in a multipage PDF | Scanning app | |
| PRINT-10 | Basic | Recognize text in a scan so it can be searched | Scanning app, text recognition | |
| PRINT-11 | Advanced | Release a confidential print job at the printer | Print service, printer | |
| PRINT-12 | Advanced | Print labels or receipts on special paper | Print service, business app | |

[Back to the task index](#find-a-task)

## Files, software and maintenance

See [GNOME's desktop guide](https://help.gnome.org/gnome-help/),
[Android backup and restore](https://support.google.com/android/answer/2819582?hl=en)
and [Windows backup](https://support.microsoft.com/en-us/windows/experience/backup-recovery/back-up-and-restore-with-windows-backup).

### Browsing and organizing files

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| FILE-01 | Basic | Browse home, desktop, documents, pictures and downloads | File manager | |
| FILE-02 | Basic | Navigate up, back and forward or type a path directly | File manager | |
| FILE-03 | Basic | Show a folder as icons, a list or a detailed table | File manager | |
| FILE-04 | Basic | Sort and group by name, type, size or modification time | File manager | |
| FILE-05 | Basic | Preview a file without opening its editor | File manager, preview service | |
| FILE-06 | Basic | Show extensions, hidden files and file properties | File manager | |
| FILE-07 | Basic | Create, rename and duplicate files and folders | File manager | |
| FILE-08 | Basic | Select several items by range or individually | File manager | |
| FILE-09 | Basic | Copy, move or link items by drag and drop or keyboard | File manager | |
| FILE-10 | Basic | Open folders in separate tabs or side by side | File manager | |
| FILE-11 | Basic | Bookmark frequent locations and tag related items | File manager | |
| FILE-12 | Basic | Find files recursively using names, contents, dates and size | File manager, search service | |
| FILE-13 | Basic | Open a search result's containing folder | File manager | |
| FILE-14 | Basic | See the real location of a shortcut and repair a broken link | File manager | |
| FILE-15 | Basic | Choose an app for one file or change the default for its type | File manager, app associations | |
| FILE-16 | Basic | Move items to the trash, restore them or empty it | File manager | |
| FILE-17 | Basic | See when a deletion will be permanent | File manager | |
| FILE-18 | Advanced | Batch rename with a preview of the results | File manager | |
| FILE-19 | Advanced | Save a search that updates as files change | File manager | |
| FILE-20 | Advanced | View and change ownership and read, write and execute permissions | File manager, storage permissions | |

### Saving and transferring files

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SAVE-01 | Basic | Open one or more files from the app that needs them | File picker, app | |
| SAVE-02 | Basic | Save under a different name, format or location | File picker, app | |
| SAVE-03 | Basic | Return to the last folder used for a particular task | File picker, app | |
| SAVE-04 | Basic | Confirm replacement and see which file would be lost | File picker, app | |
| SAVE-05 | Basic | Give an app access to selected files or a chosen folder | File picker, OS permissions | |
| SAVE-06 | Basic | Recover a draft after an app closes unexpectedly | App, recovery storage | |
| SAVE-07 | Basic | Warn when another app changed the file being edited | Editor, storage service | |
| SAVE-08 | Basic | See progress, speed, remaining time and destination for large copies | File manager, transfer service | |
| SAVE-09 | Basic | Pause, resume or cancel a transfer and identify incomplete files | File manager, transfer service | |
| SAVE-10 | Basic | Compare conflicting files and replace, skip or keep both | File manager, transfer service | |
| SAVE-11 | Basic | Recover from a full disk or disconnected drive without losing the source | Storage service, transfer service | |
| SAVE-12 | Basic | Identify unreadable files in a partly successful batch | Transfer service | |
| SAVE-13 | Basic | Create and extract archives and preview their contents | Archive app, file manager | |
| SAVE-14 | Basic | Open a password-protected archive | Archive app, credential prompt | |
| SAVE-15 | Advanced | Extract only selected entries and handle nested folders safely | Archive app, destination picker | |
| SAVE-16 | Advanced | Compare file contents or check a published checksum | File utilities | |
| SAVE-17 | Advanced | Preserve permissions, timestamps and links when copying between drives | Transfer service, filesystems | |

### Storage and volumes

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| DISK-01 | Basic | See free space per drive and usage by app or file category | Storage settings, filesystem service | |
| DISK-02 | Basic | Locate large files, duplicates and disposable caches | Storage settings, file manager | |
| DISK-03 | Basic | Free space without removing personal documents | Storage settings, filesystem service | |
| DISK-04 | Basic | Choose the default storage location for downloads and media | OS settings, apps | |
| DISK-05 | Basic | Name, format and mount a drive for use on chosen devices | Storage settings, filesystem service | |
| DISK-06 | Basic | Open an encrypted volume and lock it again | Storage service, credential prompt | |
| DISK-07 | Basic | Check drive health and receive failure warnings | Storage diagnostics, device | |
| DISK-08 | Basic | Repair filesystem errors and see which items were affected | Disk utility, recovery | |
| DISK-09 | Advanced | Create, resize and remove partitions with a preview | Disk utility | |
| DISK-10 | Advanced | Attach a disk image as a virtual drive | Disk utility, storage service | |
| DISK-11 | Advanced | Combine drives for capacity or redundancy and replace a failed member | Storage manager | |
| DISK-12 | Advanced | Set storage limits per user or project | Storage administration | |
| DISK-13 | Advanced | Choose automatic mounting and read-only access for a volume | Storage settings, filesystem service | |

### Installing and managing apps

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| APP-01 | Basic | Browse, search and compare apps by purpose | App store, package manager | |
| APP-02 | Basic | Check publisher, price, compatibility, size and requested access | App store, package manager | |
| APP-03 | Basic | Install an app and see progress, failure reasons and retry options | App store, package manager | |
| APP-04 | Basic | Cancel an installation and recover unused space | App store, package manager | |
| APP-05 | Basic | Review pending updates and read what changed | App store, package manager | |
| APP-06 | Basic | Update one app or all apps automatically | App store, package manager | |
| APP-07 | Basic | Uninstall an app and choose whether to retain its data | App store, package manager | |
| APP-08 | Basic | Reinstall a purchased app on another authorized device | App store, purchase account | |
| APP-09 | Basic | Repair or reset an app without resetting the whole device | OS app settings | |
| APP-10 | Basic | Choose defaults for web links, email, maps and media | OS app associations | |
| APP-11 | Basic | Control background activity and startup behavior per app | OS app settings, scheduler | |
| APP-12 | Basic | See app version, storage use and last access to permissions | OS app settings | |
| APP-13 | Advanced | Install an approved package from a file or alternate source | App store, package manager | |
| APP-14 | Advanced | Manage software sources and choose a release channel | App store, package manager | |
| APP-15 | Advanced | Keep a working version or roll back an incompatible update | App store, package manager | |
| APP-16 | Advanced | Use an isolated environment for legacy or foreign applications | Compatibility service, app runtime | |

### Working across apps

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| HAND-01 | Basic | Share a photo, passage or link with a chosen app from a common menu | OS share sheet, receiving app | |
| HAND-02 | Basic | Preview the recipient and content before sending to a suggested contact | OS share sheet, messaging app | |
| HAND-03 | Basic | Drag selected text, pictures or files from one window to another | Desktop drag and drop, apps | |
| HAND-04 | Basic | Open an address in maps or a phone number in the dialer | OS link handlers, maps or phone | |
| HAND-05 | Basic | Open a meeting link in an installed client or stay in the browser | Browser, app associations | |
| HAND-06 | Basic | Pick a photo without exposing the whole library to a requesting app | System photo picker, app permissions | |
| HAND-07 | Basic | Edit an attachment in another app and return the changed copy to a draft | Mail client, editor, document service | |
| HAND-08 | Basic | Return from an external sign-in or checkout to the right app and account | OS link handling, requesting app | |
| HAND-09 | Basic | Cancel an app chooser or sharing prompt without sending anything | OS chooser, requesting app | |
| HAND-10 | Advanced | Review and reset which apps may handle a custom link scheme | OS app associations | |
| HAND-11 | Advanced | Permit an automation to control specific app actions and withdraw that permission | OS automation, app permissions | |
| HAND-12 | Advanced | See what happened when a receiving app closed midway through a handoff | App communication service, sender | |

### Privacy and protection

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SAFE-01 | Basic | Review which apps can see files, location, contacts and calendars | OS privacy, permissions | |
| SAFE-02 | Basic | Grant access once, during use or until revoked | OS privacy, permissions | |
| SAFE-03 | Basic | Allow an approximate location or selected photos only | OS privacy, permissions | |
| SAFE-04 | Basic | Revoke a grant while an app is open and see that access stopped | OS privacy, permissions | |
| SAFE-05 | Basic | See recent use of sensitive data and devices | OS privacy, permissions | |
| SAFE-06 | Basic | Choose whether to send usage statistics and crash reports | OS privacy, permissions | |
| SAFE-07 | Basic | Clear search history, recent items and personalized suggestions | OS privacy, permissions | |
| SAFE-08 | Basic | Prevent one app from silently reading another app's private data | OS isolation, storage | |
| SAFE-09 | Basic | Ask for administrator approval for a specific system change | OS authorization prompt | |
| SAFE-10 | Basic | Encrypt a device and store its recovery key separately | Storage encryption, recovery | |
| SAFE-11 | Basic | Store credentials in an unlockable vault | OS credential service | |
| SAFE-12 | Basic | Review suspicious files and restore or remove quarantined items | Download protection, file scanner | |
| SAFE-13 | Basic | Choose which apps may accept incoming connections | Firewall, network settings | |
| SAFE-14 | Basic | Locate, ring or lock a missing device | Device account, location service | |
| SAFE-15 | Basic | Request remote erasure and see whether the device received it | Device account, remote management | |
| SAFE-16 | Advanced | Manage trusted certificates and inspect expiry | Credential service, trust settings | |
| SAFE-17 | Advanced | Check boot integrity and see warnings about unexpected changes | Boot manager, device security | |
| SAFE-18 | Advanced | Restrict data transfer between managed and personal accounts | Work profile, sharing controls | |

### Online accounts and recovery

[Google Account Help](https://support.google.com/accounts/?hl=en) illustrates
the account provider's role across browsers, devices and apps.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| AUTH-01 | Basic | Register an account and confirm an email address or phone number | Account provider, email or SMS | |
| AUTH-02 | Basic | Change a primary address, password or recovery contact | Account settings | |
| AUTH-03 | Basic | Add a second sign-in factor and keep recovery codes somewhere safe | Account provider, authenticator | |
| AUTH-04 | Basic | Approve a familiar sign-in or deny an unexpected prompt | Identity provider, trusted device | |
| AUTH-05 | Basic | Regain access after losing a phone or replacing a security key | Account recovery, backup factor | |
| AUTH-06 | Basic | Review recent sign-ins and sign out a lost device or public computer | Account session manager | |
| AUTH-07 | Basic | Switch between accounts without posting or buying under the wrong name | App account chooser, provider | |
| AUTH-08 | Basic | Choose what a connected app may read or change before linking it | Identity provider, app consent | |
| AUTH-09 | Basic | Disconnect a linked app and see what data it may already have copied | Account permissions, linked service | |
| AUTH-10 | Basic | Export account data and close an account with outstanding subscriptions visible | Account provider, billing, export | |
| AUTH-11 | Advanced | Add a backup passkey or hardware key and remove an obsolete one | Account credentials, security device | |
| AUTH-12 | Advanced | Appoint a recovery contact or arrange access to selected data after death | Account recovery, designated contact | |

### Families and shared devices

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CARE-01 | Basic | Create a child profile with separate files and contacts | Family settings, child account | |
| CARE-02 | Basic | Approve app downloads and purchases | Family settings, child account | |
| CARE-03 | Basic | Set daily time limits and bedtime schedules | Family settings, child account | |
| CARE-04 | Basic | Request extra time and see when the exception ends | Family settings, child account | |
| CARE-05 | Basic | Limit games, websites and media by age | Family settings, browser, store | |
| CARE-06 | Basic | Choose who can contact a child or join a game | Communication apps, family settings | |
| CARE-07 | Basic | Review activity with the monitored person aware of the setting | Family settings, child account | |
| CARE-08 | Basic | Set up a shared family calendar, album or shopping list | Family account, sharing apps | |
| CARE-09 | Advanced | Share subscriptions without sharing a password | Store, family account | |
| CARE-10 | Advanced | Restrict changes to account or privacy settings on a shared device | OS accounts, administration | |

### Updates and recovery

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| UPDATE-01 | Basic | Check system version and available security or feature updates | OS updater, recovery | |
| UPDATE-02 | Basic | See download size, required space, power needs and restart impact | OS updater, recovery | |
| UPDATE-03 | Basic | Schedule updates around work and defer a restart | OS updater, recovery | |
| UPDATE-04 | Basic | Resume an interrupted download and see installation progress | OS updater, recovery | |
| UPDATE-05 | Basic | Return to a bootable version after an interrupted update | OS updater, recovery | |
| UPDATE-06 | Basic | Review update history and diagnose a failed installation | OS updater, recovery | |
| UPDATE-07 | Basic | Back up selected folders, settings and app data | Backup service | |
| UPDATE-08 | Basic | Choose an external disk, network destination or cloud backup | Backup service, storage provider | |
| UPDATE-09 | Basic | Schedule backups and see the last successful run and exclusions | Backup service | |
| UPDATE-10 | Basic | Restore one file or an earlier version without replacing everything | Backup service, file manager | |
| UPDATE-11 | Basic | Restore a whole device after loss or disk failure | Backup service, setup | |
| UPDATE-12 | Basic | Start in safe mode to diagnose a startup problem | OS updater, recovery | |
| UPDATE-13 | Basic | Repair startup from a recovery environment | OS updater, recovery | |
| UPDATE-14 | Basic | Reset the system while keeping personal files | OS updater, recovery | |
| UPDATE-15 | Basic | Erase personal data and unlink accounts before resale | Recovery, device account | |
| UPDATE-16 | Advanced | Create bootable recovery media on another computer | Recovery tools, removable drive | |
| UPDATE-17 | Advanced | Manage backup retention, encryption and space limits | Backup service, credentials | |
| UPDATE-18 | Advanced | Restore a point-in-time filesystem snapshot | Snapshot service, recovery | |
| UPDATE-19 | Advanced | Check whether a backup can be restored before relying on it | Backup service, recovery tools | |

### Troubleshooting and support

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| HELP-01 | Basic | Find device specifications, OS build, free memory and uptime | System information, diagnostics | |
| HELP-02 | Basic | See running apps and their processor, memory, disk and network use | Task manager | |
| HELP-03 | Basic | Close an unresponsive app and keep other work running | Task manager, session manager | |
| HELP-04 | Basic | Identify a program draining power or filling a disk | Task manager, storage settings | |
| HELP-05 | Basic | See what failed and get an actionable explanation | OS errors, affected app | |
| HELP-06 | Basic | Find help offline and search support articles online | Help viewer, support site | |
| HELP-07 | Basic | Run guided checks for sound, display, printing and connectivity | System information, diagnostics | |
| HELP-08 | Basic | Review a crash report and remove private information before sharing | Diagnostics, support app | |
| HELP-09 | Advanced | Inspect service status, restart a failed service and read its logs | Service manager, log viewer | |
| HELP-10 | Advanced | Trace startup delays and recurring performance spikes | Performance tools | |
| HELP-11 | Advanced | Inspect scheduled tasks and their last completion status | Task scheduler | |
| HELP-12 | Advanced | Run memory and storage diagnostics outside a normal session | Recovery tools, hardware | |

[Back to the task index](#find-a-task)

## Web browser

Browser controls draw on [Firefox features](https://support.mozilla.org/en-US/kb/get-started-firefox-overview-main-features),
[Firefox settings](https://support.mozilla.org/en-US/kb/firefox-options-preferences-and-settings)
and [Chrome Help](https://support.google.com/chrome/?hl=en).
For alternative ways to read, navigate and enter text, see
[W3C accessibility tools and techniques](https://www.w3.org/WAI/people-use-web/tools-techniques/).

### Navigation and search

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| NAV-01 | Basic | Open a typed or pasted address and distinguish it from a search | Browser address bar | |
| NAV-02 | Basic | See the full address, site identity and connection information | Browser address bar | |
| NAV-03 | Basic | Choose a default search engine and use another for one query | Browser address bar | |
| NAV-04 | Basic | Control suggestions from history, bookmarks and online providers | Browser address bar | |
| NAV-05 | Basic | Switch to a matching open tab from search results | Browser address bar | |
| NAV-06 | Basic | Copy an address and share a link without optional tracking parameters | Browser address bar | |
| NAV-07 | Basic | Open a link from another app in the intended browser profile | OS link handling, browser | |
| NAV-08 | Basic | Follow a link in place, in a new tab or in another window | Browser navigation | |
| NAV-09 | Basic | Go back and forward without losing the reading position | Browser history, page | |
| NAV-10 | Basic | Reload a page or stop a slow load | Browser navigation | |
| NAV-11 | Basic | Distinguish a missing page, an offline device and a server error | Browser error page, network | |
| NAV-12 | Basic | Choose a home page, startup pages and new tab shortcuts | Browser settings | |
| NAV-13 | Basic | Search selected words from the context menu | Browser selection, search | |
| NAV-14 | Basic | Search using voice, a photo or part of the screen | Browser search, search provider | |
| NAV-15 | Basic | Scan a QR code and preview its destination | Browser, camera | |
| NAV-16 | Advanced | Use a keyword to search a particular website | Browser address bar | |
| NAV-17 | Advanced | Reload without cached resources when a page is stale | Browser cache, navigation | |
| NAV-18 | Advanced | Open an internationalized domain and inspect its exact hostname | Browser address bar, site identity | |

### Tabs and sessions

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TAB-01 | Basic | Create, close, duplicate and reorder tabs | Browser tab manager | |
| TAB-02 | Basic | Reopen a closed tab or an entire closed window | Browser tab manager | |
| TAB-03 | Basic | Pin important tabs so they stay easy to find | Browser tab manager | |
| TAB-04 | Basic | Switch tabs by keyboard, touch gestures or previews | Browser tab manager | |
| TAB-05 | Basic | Search across open tabs and windows by title or address | Browser tab manager | |
| TAB-06 | Basic | Move tabs between windows and displays | Browser tab manager | |
| TAB-07 | Basic | Select several tabs and close all except the ones to keep | Browser tab manager | |
| TAB-08 | Basic | Name, color, collapse and reopen tab groups | Browser tab manager | |
| TAB-09 | Basic | Compare two pages side by side | Browser windows, window manager | |
| TAB-10 | Basic | Identify and mute the tab playing sound | Tab manager, media controls | |
| TAB-11 | Basic | Warn before closing a form with unsaved edits | Browser session, page | |
| TAB-12 | Basic | Continue the previous session after a normal restart | Browser session store | |
| TAB-13 | Basic | Recover windows and tabs after a crash | Browser session store | |
| TAB-14 | Basic | Unload idle tabs while keeping calls and active work running | Browser resource manager | |
| TAB-15 | Advanced | Keep selected sites active despite memory saving | Browser performance settings | |
| TAB-16 | Advanced | Save and share a set of tabs for a project | Tab groups, sharing service | |
| TAB-17 | Advanced | Stop a frozen tab or extension independently | Browser task manager | |

### History and saved pages

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| MARK-01 | Basic | Bookmark a page and edit its title and folder | Browser library | |
| MARK-02 | Basic | Show favorite sites on a toolbar or start page | Browser library | |
| MARK-03 | Basic | Search, move and organize saved links | Browser library | |
| MARK-04 | Basic | Save an article to a reading list and mark it read | Browser library | |
| MARK-05 | Basic | Keep a readable copy available offline | Browser storage, reading list | |
| MARK-06 | Basic | Find a previously visited page by title, address or date | Browser library | |
| MARK-07 | Basic | Remove a specific visit or a site's entries from history | Browser library | |
| MARK-08 | Basic | Clear data for a selected time range and see what will be removed | Browser privacy settings | |
| MARK-09 | Basic | Import bookmarks and history from another browser | Browser library | |
| MARK-10 | Basic | Export bookmarks to a portable file | Browser library | |
| MARK-11 | Basic | Send a page to another signed-in device | Browser sync, device picker | |
| MARK-12 | Basic | Open tabs from another computer or phone | Browser sync, tab manager | |
| MARK-13 | Advanced | Subscribe to updates from a feed | Browser, feed reader | |
| MARK-14 | Advanced | Save all open tabs into a bookmark folder | Browser library | |

### Reading and accessibility

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| READ-01 | Basic | Find text on a page and jump between matches | Browser page view | |
| READ-02 | Basic | Select and copy text, images or links | Browser page view | |
| READ-03 | Basic | Zoom one site, set a default zoom and reset it | Browser page view | |
| READ-04 | Basic | Enlarge only text or set a minimum font size | Browser page view | |
| READ-05 | Basic | Read a simplified article without surrounding menus | Reader mode | |
| READ-06 | Basic | Change reading width, font, line spacing and background | Reader mode | |
| READ-07 | Basic | Hear a page read aloud and pause or resume speech | Browser, speech service | |
| READ-08 | Basic | Translate a page or selected passage and switch back to the original | Browser translation | |
| READ-09 | Basic | Set preferred content languages and exceptions to translation | Browser language settings | |
| READ-10 | Basic | Navigate links, controls and headings without a mouse | Browser focus, accessibility | |
| READ-11 | Basic | Expose names, roles, states and live updates to a screen reader | Browser accessibility tree, OS | |
| READ-12 | Basic | Navigate and select text with a movable keyboard caret | Browser page view | |
| READ-13 | Basic | Respect contrast, color scheme and reduced motion preferences | Browser rendering, OS settings | |
| READ-14 | Basic | Read complex scripts, vertical writing and mixed languages | Browser text engine, fonts | |
| READ-15 | Basic | Switch between mobile and desktop site layouts | Browser page view | |
| READ-16 | Basic | Share a link that highlights a passage | Browser selection, sharing | |
| READ-17 | Basic | Capture the visible area or an entire scrolling page | Browser screenshot tool | |
| READ-18 | Advanced | Apply custom fonts and colors to difficult pages | Browser appearance settings | |
| READ-19 | Advanced | Inspect image descriptions or request descriptions for unlabeled images | Browser accessibility, image service | |

### Forms and authentication

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| FORM-01 | Basic | Enter text, dates, times and numbers using appropriate controls | Browser forms | |
| FORM-02 | Basic | Select options, tick boxes and submit a form by keyboard | Browser forms | |
| FORM-03 | Basic | Find invalid fields and correct them without losing other entries | Browser forms, website | |
| FORM-04 | Basic | Fill names, addresses and phone numbers from saved profiles | Browser autofill | |
| FORM-05 | Basic | Choose among saved addresses and remove outdated details | Browser autofill | |
| FORM-06 | Basic | Fill a payment card after approval and edit saved cards | Browser autofill, payment provider | |
| FORM-07 | Basic | Generate a strong password when creating an account | Password manager | |
| FORM-08 | Basic | Save, update, reveal or remove a login for a specific site | Password manager, OS unlock | |
| FORM-09 | Basic | Choose the right login when multiple accounts share a site | Password manager | |
| FORM-10 | Basic | Sign in with a passkey on this device or a nearby phone | Browser authentication, credential service | |
| FORM-11 | Basic | Use a physical security key when a site requests it | Browser authentication, USB or NFC | |
| FORM-12 | Basic | Complete a one-time code or approval on a second device | Browser forms, authenticator | |
| FORM-13 | Basic | Sign in through an identity provider and return to the original page | Browser redirects, identity provider | |
| FORM-14 | Basic | Complete a bank confirmation in another app and return to checkout | Browser, OS link handling, bank | |
| FORM-15 | Basic | Review a warning before resubmitting a purchase or other form | Browser navigation, website | |
| FORM-16 | Advanced | Review reused or exposed credentials and open the password change page | Password manager, account provider | |
| FORM-17 | Advanced | Import or export logins with a warning about readable files | Password manager, file picker | |
| FORM-18 | Advanced | Choose a client certificate for a work or government portal | Browser authentication, OS credentials | |
| FORM-19 | Advanced | Keep separate account sessions for the same site in different tabs | Browser containers, site storage | |

### Downloads and documents

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| WEBFILE-01 | Basic | Choose a download folder or ask where to save each file | Browser downloads, file manager | |
| WEBFILE-02 | Basic | Check the source, name, size and progress of a download | Browser downloads, file manager | |
| WEBFILE-03 | Basic | Pause, cancel, resume or retry an interrupted download | Browser downloads, file manager | |
| WEBFILE-04 | Basic | Resolve a duplicate name before replacing a file | Browser downloads, file manager | |
| WEBFILE-05 | Basic | Open a completed file or reveal it in its folder | Browser downloads, file manager | |
| WEBFILE-06 | Basic | Remove a download history entry independently of deleting the file | Browser downloads, file manager | |
| WEBFILE-07 | Basic | Review a blocked or potentially unsafe download | Browser download protection | |
| WEBFILE-08 | Basic | Control whether a site may start multiple downloads | Browser site permissions | |
| WEBFILE-09 | Basic | Save a picture, media file or a complete page for later | Browser downloads, file manager | |
| WEBFILE-10 | Basic | Upload one file, several files or a folder | Browser file picker, website | |
| WEBFILE-11 | Basic | Drag an attachment onto a form or paste a screenshot | Browser drag and drop, clipboard | |
| WEBFILE-12 | Basic | Take a photo directly for an upload | Browser file picker, camera | |
| WEBFILE-13 | Basic | Preview a PDF, navigate thumbnails and search its text | Browser PDF viewer | |
| WEBFILE-14 | Basic | Fill a PDF form and save a copy with the entries intact | Browser PDF viewer, storage | |
| WEBFILE-15 | Basic | Highlight, draw or add a signature image to a PDF | Browser PDF viewer | |
| WEBFILE-16 | Basic | Print a web page or PDF with scale, margins and page ranges | Browser print preview, OS printing | |
| WEBFILE-17 | Advanced | Choose between an internal viewer and an external app per file type | Browser settings, OS associations | |
| WEBFILE-18 | Advanced | Let a web editor save changes to a selected local file | Browser file access, OS permissions | |

### Web audio, video and games

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| MEDIA-01 | Basic | Play, pause, seek and adjust playback speed and volume | Browser media player | |
| MEDIA-02 | Basic | Watch full screen and return to the same point on the page | Browser media player | |
| MEDIA-03 | Basic | Choose subtitles, audio description and language tracks | Browser media player | |
| MEDIA-04 | Basic | Watch in a floating window while using another app | Browser media player | |
| MEDIA-05 | Basic | Control playback from a headset or system media panel | Browser media session, OS audio | |
| MEDIA-06 | Basic | Allow or block automatic playback per site | Browser media settings | |
| MEDIA-07 | Basic | Watch a live stream and return to the live position | Browser streaming, website | |
| MEDIA-08 | Basic | Continue playback when bandwidth or screen size changes | Streaming player, network | |
| MEDIA-09 | Basic | Play licensed subscription content on an authorized device | Browser protected media, provider | |
| MEDIA-10 | Basic | Send video to a TV and control it from the browser | Browser casting, receiver | |
| MEDIA-11 | Basic | Use a microphone, camera and speakers in a web meeting | Browser real-time media, OS devices | |
| MEDIA-12 | Basic | Share a selected tab with sound and stop without leaving the meeting | Browser capture, OS sharing | |
| MEDIA-13 | Advanced | Play a 3D game with accelerated graphics and controller input | Browser graphics, gamepad service | |
| MEDIA-14 | Advanced | Capture the pointer for a game and release it with a known shortcut | Browser input, game | |
| MEDIA-15 | Advanced | Play interactive audio or use a MIDI instrument with a web app | Browser audio, device permissions | |

### Site control and privacy

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PRIV-01 | Basic | See and reset the permissions granted to a site | Browser site permissions | |
| PRIV-02 | Basic | Grant location, microphone or camera use for a limited time | Browser site permissions | |
| PRIV-03 | Basic | Change the camera or microphone used by a site | Browser media settings, OS | |
| PRIV-04 | Basic | Allow or block site notifications and remove unwanted subscriptions | Browser site permissions | |
| PRIV-05 | Basic | Block pop-ups and redirects with exceptions for trusted sites | Browser site permissions | |
| PRIV-06 | Basic | Control clipboard access and requests to open an external app | Browser site permissions | |
| PRIV-07 | Basic | Check which site is capturing a screen or device and stop it | Browser indicators, OS capture | |
| PRIV-08 | Basic | Limit cross-site tracking and third-party cookies | Browser tracking protection | |
| PRIV-09 | Basic | Make a temporary exception for a broken login or embedded service | Browser tracking protection | |
| PRIV-10 | Basic | See storage use and clear one site's cookies and offline data | Browser storage settings | |
| PRIV-11 | Basic | Open a private window and understand what remains after closing it | Browser private sessions | |
| PRIV-12 | Basic | Clear selected data automatically on exit | Browser privacy settings | |
| PRIV-13 | Basic | Read a certificate warning and return to a safe page | Browser connection warnings | |
| PRIV-14 | Basic | Receive a warning about suspected impersonation or harmful pages | Browser site protection | |
| PRIV-15 | Basic | Prefer secure connections and see insecure page elements | Browser connection policy | |
| PRIV-16 | Advanced | Choose an encrypted DNS provider and review fallback behavior | Browser networking | |
| PRIV-17 | Advanced | Control scripts, images, background syncing and persistent storage per site | Browser site permissions | |
| PRIV-18 | Advanced | Inspect certificate names, issuer and validity dates | Browser certificate viewer | |
| PRIV-19 | Advanced | Isolate site data and prevent unrelated pages from reading it | Browser site isolation, storage | |

### Browser setup and extensions

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PROFILE-01 | Basic | Make this browser the default for web links | Browser setup, OS associations | |
| PROFILE-02 | Basic | Use separate work and personal profiles | Browser profiles, settings | |
| PROFILE-03 | Basic | Open a guest session without exposing saved accounts | Browser profiles, settings | |
| PROFILE-04 | Basic | Choose which bookmarks, settings, logins and history sync | Browser sync, account | |
| PROFILE-05 | Basic | Pause sync, resolve a sign-in error or disconnect another device | Browser sync, account | |
| PROFILE-06 | Basic | Change toolbar buttons, themes and keyboard behavior | Browser profiles, settings | |
| PROFILE-07 | Basic | Install a browser extension and review its requested permissions | Extension manager | |
| PROFILE-08 | Basic | Restrict an extension to selected sites or allow it on demand | Extension manager | |
| PROFILE-09 | Basic | Choose whether an extension can run in private windows | Extension manager | |
| PROFILE-10 | Basic | Disable, update or remove an extension causing trouble | Extension manager | |
| PROFILE-11 | Basic | Check browser version and restart to apply an update | Browser updater, OS package manager | |
| PROFILE-12 | Basic | Reset problem settings without losing saved bookmarks | Browser profiles, settings | |
| PROFILE-13 | Advanced | Choose hardware acceleration and battery or memory saving modes | Browser performance settings | |
| PROFILE-14 | Advanced | Inspect policies imposed by an organization | Browser policy viewer | |
| PROFILE-15 | Advanced | Back up a profile and migrate its local data | Browser profiles, file manager | |

### Web apps and interoperability

See the [MDN web API index](https://developer.mozilla.org/en-US/docs/Web/API)
and [progressive web app guide](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/What_is_a_progressive_web_app)
for the browser interfaces behind these tasks.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| WEBAPP-01 | Basic | Read pages with modern HTML, responsive CSS, web fonts and images | Browser engine, website | |
| WEBAPP-02 | Basic | Run interactive JavaScript apps with dynamic navigation and forms | Browser engine, website | |
| WEBAPP-03 | Basic | Keep a shopping cart or draft between visits | Browser site storage, website | |
| WEBAPP-04 | Basic | Receive live scores, messages and delivery updates without reloading | Browser network, live service | |
| WEBAPP-05 | Basic | Install a site as a standalone app and launch it from the desktop | Browser web apps, OS launcher | |
| WEBAPP-06 | Basic | Open a supported web app offline and see what is available | Service worker, local storage | |
| WEBAPP-07 | Basic | Queue edits while offline and reconcile them on reconnect | Web app, browser storage, server | |
| WEBAPP-08 | Basic | Receive an approved push alert with the app window closed | Browser push, OS notifications | |
| WEBAPP-09 | Basic | Open a supported link or file directly in an installed web app | Browser web apps, OS associations | |
| WEBAPP-10 | Basic | Share text, links and files through the system share menu | Browser sharing, OS share sheet | |
| WEBAPP-11 | Basic | Remove a web app and choose whether to clear its data | Browser web apps, site storage | |
| WEBAPP-12 | Advanced | Run computational tools compiled to WebAssembly | Browser runtime, web app | |
| WEBAPP-13 | Advanced | Use background workers without freezing input or scrolling | Browser workers, page | |
| WEBAPP-14 | Advanced | Connect a selected Bluetooth, USB, serial or human interface device | Browser device chooser, OS | |
| WEBAPP-15 | Advanced | Keep the screen awake for directions or a recipe | Browser wake lock, power service | |
| WEBAPP-16 | Advanced | Exchange live audio, video or data with another browser using WebRTC | Browser real-time communication, peer | |
| WEBAPP-17 | Advanced | Use immersive scenes with a compatible headset | Browser immersive APIs, headset | |

### Browser developer tools

The [DevTools overview](https://developer.chrome.com/docs/devtools/overview)
groups inspection tools by the part of a page under investigation.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TOOLS-01 | Advanced | Inspect elements, computed styles and layout | Browser developer tools | |
| TOOLS-02 | Advanced | Preview different screen sizes and touch behavior | Browser developer tools | |
| TOOLS-03 | Advanced | Read console errors and debug scripts with breakpoints | Browser developer tools | |
| TOOLS-04 | Advanced | Inspect network requests, response headers, timings and redirects | Browser developer tools | |
| TOOLS-05 | Advanced | Simulate offline and slow connections | Browser developer tools | |
| TOOLS-06 | Advanced | Inspect cookies, local databases, caches and service workers | Browser developer tools | |
| TOOLS-07 | Advanced | Profile frame rate, processor use and memory growth | Browser developer tools | |
| TOOLS-08 | Advanced | Inspect accessibility roles, names and contrast | Browser developer tools | |
| TOOLS-09 | Advanced | Debug a page running on a paired phone or tablet | Browser developer tools, paired device | |
| TOOLS-10 | Advanced | Automate repeatable browser interactions for a web app | Browser automation, test driver | |

[Back to the task index](#find-a-task)

## Communication with people

Examples come from [Google Messages](https://support.google.com/messages/?hl=en),
[Signal group chats](https://support.signal.org/hc/en-us/articles/360007319331-Group-chats),
[Gmail Help](https://support.google.com/mail/?hl=en),
[Meet Help](https://support.google.com/meet/?hl=en) and
[Calendar Help](https://support.google.com/calendar/?hl=en).
These tasks may run in a native client or a browser. A carrier, employer or
service provider can determine which options are available.

### Contacts and identity

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CONTACT-01 | Basic | Save a name, photo, pronunciation and multiple ways to reach someone | Contacts app, address book | |
| CONTACT-02 | Basic | Add a caller or sender directly from a conversation | Phone or messaging app, contacts | |
| CONTACT-03 | Basic | Search by name, nickname, organization, number or email | Contacts app, address book | |
| CONTACT-04 | Basic | Merge duplicates and separate people joined by mistake | Contacts app, address book | |
| CONTACT-05 | Basic | Create groups, favorites and emergency contacts | Contacts app, address book | |
| CONTACT-06 | Basic | Keep personal and work directories separate | Contacts, account service | |
| CONTACT-07 | Basic | Share selected contact fields as a contact card | Contacts app, address book | |
| CONTACT-08 | Basic | Import and export contacts in vCard or CSV format | Contacts app, address book | |
| CONTACT-09 | Basic | Sync changes across devices and restore accidentally deleted entries | Contacts, sync service | |
| CONTACT-10 | Basic | Set the name, picture and pronouns shown to others | Account profile, communication app | |
| CONTACT-11 | Basic | Choose who can find an account by phone number or email | Account privacy, directory | |
| CONTACT-12 | Advanced | Look up coworkers by team, role and availability | Organization directory, presence service | |
| CONTACT-13 | Advanced | Use a shared address book through CardDAV | Contacts, directory server | |

### Phone calls and carrier messaging

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PHONE-01 | Basic | Dial a number or call from contacts, a web page or recent calls | Phone app, carrier | |
| PHONE-02 | Basic | Answer, decline, silence or reply with a short message | Phone app, carrier | |
| PHONE-03 | Basic | See caller identification and suspected spam warnings | Phone app, carrier | |
| PHONE-04 | Basic | Mute, use speakerphone or switch to a headset | Phone app, OS audio | |
| PHONE-05 | Basic | Enter keypad tones for an automated menu | Phone app, carrier | |
| PHONE-06 | Basic | Hold a call, switch between callers or merge calls | Phone app, carrier | |
| PHONE-07 | Basic | Review missed calls and return a call from a notification | Phone app, carrier | |
| PHONE-08 | Basic | Record a voicemail greeting and listen to saved messages | Phone app, carrier | |
| PHONE-09 | Basic | Read voicemail transcripts when available | Phone app, voicemail service | |
| PHONE-10 | Basic | Block a number and manage unknown callers | Phone app, carrier | |
| PHONE-11 | Basic | Choose a SIM for calls, texts or data | Phone settings, carrier | |
| PHONE-12 | Basic | Make and receive calls over Wi-Fi where supported | Phone app, carrier | |
| PHONE-13 | Basic | Call emergency services from a locked device where supported | Lock screen, telephony service | |
| PHONE-14 | Basic | Receive local emergency broadcasts and distinguish them from app alerts | Carrier, OS alerts | |
| PHONE-15 | Basic | Send and receive SMS texts and MMS photos | Messages app, carrier | |
| PHONE-16 | Basic | See whether a message uses RCS or carrier text and what happens on fallback | Messages app, carrier | |
| PHONE-17 | Basic | Read a short code and insert it into the intended sign-in prompt | Messages app, OS autofill | |
| PHONE-18 | Advanced | Set up call forwarding, call waiting and caller ID preferences | Phone app, carrier | |
| PHONE-19 | Advanced | Use real-time text or a relay service for a call | Telephony accessibility, carrier | |
| PHONE-20 | Advanced | Make or answer a phone call from a paired computer | Phone link, computer, carrier | |

### Email

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| MAIL-01 | Basic | Add several accounts and see a combined or separate inbox | Mail client, mail service | |
| MAIL-02 | Basic | Read messages as threads or individual items | Mail client, mail service | |
| MAIL-03 | Basic | Compose a message and choose the sending account or alias | Mail client, mail service | |
| MAIL-04 | Basic | Address recipients with To, Cc and Bcc | Mail client, mail service | |
| MAIL-05 | Basic | Reply to one person, reply to everyone or forward | Mail client, mail service | |
| MAIL-06 | Basic | Include formatted text, links, inline images and a signature | Mail client, mail service | |
| MAIL-07 | Basic | Save an unfinished draft and continue on another device | Mail client, mail service | |
| MAIL-08 | Basic | Attach a file and switch to a shared link when it is too large | Mail client, file picker, cloud storage | |
| MAIL-09 | Basic | Preview, download or save all attachments | Mail client, file manager | |
| MAIL-10 | Basic | Undo a just-sent message during a delay or schedule delivery | Mail client, mail service | |
| MAIL-11 | Basic | Work offline and review messages waiting in the outbox | Mail client, mail service | |
| MAIL-12 | Basic | Recognize a bounce, quota problem or delivery failure and correct it | Mail client, mail service | |
| MAIL-13 | Basic | Search by sender, date, subject, phrase or attachment | Mail client, mail service | |
| MAIL-14 | Basic | Mark read, flag, archive, label or move selected messages | Mail client, mail service | |
| MAIL-15 | Basic | Snooze an email and bring it back at a chosen time | Mail client, mail service | |
| MAIL-16 | Basic | Recover deleted messages before the retention period ends | Mail client, mail service | |
| MAIL-17 | Basic | Route incoming mail with filters and rules | Mail client, mail service | |
| MAIL-18 | Basic | Report junk or impersonation and correct a mistaken spam classification | Mail client, mail service | |
| MAIL-19 | Basic | Unsubscribe from a list and block unwanted senders | Mail client, mail service | |
| MAIL-20 | Basic | Choose whether to load images from external servers | Mail client, mail service | |
| MAIL-21 | Basic | Set an automatic reply for an absence | Mail client, mail service | |
| MAIL-22 | Basic | Respond to an event invitation directly in an email | Mail client, calendar | |
| MAIL-23 | Advanced | Connect a provider using IMAP and SMTP or retrieve mail using POP | Mail settings, mail server | |
| MAIL-24 | Advanced | Open and send from a delegated or shared mailbox | Mail client, organization directory | |
| MAIL-25 | Advanced | Sign or encrypt a message and inspect its trust status | Mail client, credential service | |
| MAIL-26 | Advanced | Export a mailbox for local search and archival | Mail client, storage | |

### Instant messaging

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CHAT-01 | Basic | Start a private conversation by account, code, number or invite | Chat client, messaging service | |
| CHAT-02 | Basic | Send text, emoji, stickers, animated images and links | Chat client, messaging service | |
| CHAT-03 | Basic | Take a photo or record a short video inside a conversation | Chat client, camera | |
| CHAT-04 | Basic | Record, preview, discard and send a voice message | Chat client, microphone | |
| CHAT-05 | Basic | Listen at a different speed or read a voice message transcript | Chat client, messaging service | |
| CHAT-06 | Basic | Share a file, contact card or map pin from another app | Chat client, OS sharing | |
| CHAT-07 | Basic | Choose original or compressed quality for a photo or video | Chat client, messaging service | |
| CHAT-08 | Basic | Quote a message, reply in a thread or react to it | Chat client, messaging service | |
| CHAT-09 | Basic | Edit a sent message and see that it changed | Chat client, messaging service | |
| CHAT-10 | Basic | Distinguish removing a message locally from withdrawing it for others | Chat client, messaging service | |
| CHAT-11 | Basic | Tell queued, sent, delivered, read and failed messages apart | Chat client, messaging service | |
| CHAT-12 | Basic | Retry after reconnecting without sending a message twice | Chat client, messaging service | |
| CHAT-13 | Basic | Search messages and browse links, files and media in a conversation | Chat client, messaging service | |
| CHAT-14 | Basic | Pin a chat or save an important message | Chat client, messaging service | |
| CHAT-15 | Basic | Mute a thread for a chosen duration and archive old conversations | Chat client, messaging service | |
| CHAT-16 | Basic | Control previews, typing indicators, online status and read receipts | Chat client, messaging service | |
| CHAT-17 | Basic | Accept or decline messages from unknown people | Chat client, messaging service | |
| CHAT-18 | Basic | Block and report harassment with a choice of what to include | Chat client, messaging service | |
| CHAT-19 | Basic | Share live location for a limited time and stop early | Chat client, location service | |
| CHAT-20 | Basic | Link a desktop client and review or remove linked devices | Chat account, paired devices | |
| CHAT-21 | Basic | Transfer chat history to a replacement phone | Chat client, backup or peer | |
| CHAT-22 | Advanced | Choose a disappearing message timer and see its limits | Chat client, messaging service | |
| CHAT-23 | Advanced | Check a contact's encryption identity and respond to a device change | Chat client, contact device | |
| CHAT-24 | Advanced | Schedule a message across time zones | Chat client, messaging service | |
| CHAT-25 | Advanced | Export a selected conversation with or without media | Chat client, storage | |

### Groups and communities

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| GROUP-01 | Basic | Create a group, name it and invite selected people | Group chat, community service | |
| GROUP-02 | Basic | Join through a link or QR code and preview the destination | Group chat, community service | |
| GROUP-03 | Basic | See members, administrators and who can read earlier messages | Group chat, community service | |
| GROUP-04 | Basic | Mention a person, a role or the whole group | Group chat, community service | |
| GROUP-05 | Basic | Subscribe to topics, channels or discussion threads | Group chat, community service | |
| GROUP-06 | Basic | Run a poll and share the result | Group chat, community service | |
| GROUP-07 | Basic | Pin announcements and maintain shared resources | Group chat, community service | |
| GROUP-08 | Basic | Set alerts for mentions, replies or all messages | Group chat, community service | |
| GROUP-09 | Basic | Leave quietly or transfer ownership before leaving | Group chat, community service | |
| GROUP-10 | Advanced | Approve join requests, expire links and remove members | Group chat, community service | |
| GROUP-11 | Advanced | Assign moderators and limit who may post, call or invite | Group chat, community service | |
| GROUP-12 | Advanced | Review reports, moderate content and handle appeals | Group chat, community service | |
| GROUP-13 | Advanced | Split a community into public, private and read-only areas | Group chat, community service | |
| GROUP-14 | Advanced | Bridge notifications from issue trackers or other services | Chat integration, external service | |

### Internet calls and meetings

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CALL-01 | Basic | Start a voice or video call with a person or group | Calling app or browser, meeting service | |
| CALL-02 | Basic | Join from a link, calendar event, meeting code or guest invitation | Calling app or browser, meeting service | |
| CALL-03 | Basic | Check the camera, microphone and speakers before joining | Meeting preview, OS devices | |
| CALL-04 | Basic | Wait in a lobby and know when admitted | Calling app or browser, meeting service | |
| CALL-05 | Basic | Mute or unmute and turn video on or off | Calling app or browser, meeting service | |
| CALL-06 | Basic | Switch cameras, headsets and speakers during a call | Meeting client, OS audio and video | |
| CALL-07 | Basic | Blur or replace a background and suppress background noise | Calling app or browser, meeting service | |
| CALL-08 | Basic | See the active speaker, pin a participant or switch to a gallery | Calling app or browser, meeting service | |
| CALL-09 | Basic | Raise a hand, react and use chat while someone is speaking | Calling app or browser, meeting service | |
| CALL-10 | Basic | Enable live captions and choose the spoken language | Calling app or browser, meeting service | |
| CALL-11 | Basic | Present one tab, one window or a whole display | Meeting client, OS capture | |
| CALL-12 | Basic | Share system audio or a video's sound | Meeting client, OS audio | |
| CALL-13 | Basic | Preview what others see and stop presenting immediately | Meeting client, OS capture | |
| CALL-14 | Basic | Reduce video quality or switch to audio only on a weak link | Calling app or browser, meeting service | |
| CALL-15 | Basic | Rejoin after a drop without leaving a duplicate participant | Calling app or browser, meeting service | |
| CALL-16 | Basic | Move a call from phone to computer | Meeting service, both devices | |
| CALL-17 | Basic | Leave individually or end the meeting for everyone as host | Calling app or browser, meeting service | |
| CALL-18 | Advanced | Admit, mute or remove participants and lock the room | Calling app or browser, meeting service | |
| CALL-19 | Advanced | Give someone else presenter or host controls | Calling app or browser, meeting service | |
| CALL-20 | Advanced | Split into breakout rooms and bring participants back | Calling app or browser, meeting service | |
| CALL-21 | Advanced | Offer translated captions or an interpreter channel | Calling app or browser, meeting service | |
| CALL-22 | Advanced | Record with participant notice and control access to the result | Meeting service, recording storage | |
| CALL-23 | Advanced | Search a transcript and share minutes and action items | Meeting service, document app | |
| CALL-24 | Advanced | Dial into a meeting by telephone | Conference bridge, carrier | |
| CALL-25 | Advanced | Run a webinar with separate panelists, audience questions and polls | Calling app or browser, meeting service | |

### Calendars and coordination

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PLAN-01 | Basic | Create an event with time, place, notes and reminders | Calendar app, calendar service | |
| PLAN-02 | Basic | Set recurring events and edit one occurrence or the whole series | Calendar app, calendar service | |
| PLAN-03 | Basic | Show local time for an invitation sent from another region | Calendar app, calendar service | |
| PLAN-04 | Basic | See overlapping appointments across work and personal calendars | Calendar app, calendar service | |
| PLAN-05 | Basic | Invite people and track accepted, tentative and declined replies | Calendar app, calendar service | |
| PLAN-06 | Basic | Propose another time and send an update or cancellation | Calendar app, calendar service | |
| PLAN-07 | Basic | Add a video meeting link and join from the reminder | Calendar, meeting service | |
| PLAN-08 | Basic | Share a calendar with free/busy, read or edit access | Calendar app, calendar service | |
| PLAN-09 | Basic | Set working hours, availability and out-of-office dates | Calendar app, calendar service | |
| PLAN-10 | Basic | Import an event file and subscribe to an updating calendar feed | Calendar app, calendar service | |
| PLAN-11 | Basic | Coordinate a family task list and assign due dates | Tasks app, sharing service | |
| PLAN-12 | Advanced | Find a common time and reserve a meeting room | Scheduling service, room directory | |
| PLAN-13 | Advanced | Publish available appointment slots without exposing other events | Calendar app, calendar service | |
| PLAN-14 | Advanced | Delegate calendar management and send invitations on behalf of someone | Calendar app, calendar service | |
| PLAN-15 | Advanced | Sync calendars across providers through CalDAV | Calendar, calendar server | |

### Social networks and publishing

For the broadcaster's side of a live conversation, see
[YouTube's live streaming guide](https://support.google.com/youtube/answer/2474026).

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SOCIAL-01 | Basic | Follow people and topics and choose a chronological or recommended feed | Social app or browser, platform | |
| SOCIAL-02 | Basic | Search public posts, tags, videos and communities | Social app or browser, platform | |
| SOCIAL-03 | Basic | Post text, images or clips with a caption and alternative text | Social app or browser, platform | |
| SOCIAL-04 | Basic | Choose a public, private or limited audience before posting | Social app or browser, platform | |
| SOCIAL-05 | Basic | Publish a temporary story or a longer article | Social app or browser, platform | |
| SOCIAL-06 | Basic | Comment, reply, react, repost or share privately | Social app or browser, platform | |
| SOCIAL-07 | Basic | Save a post or video for later and organize collections | Social app or browser, platform | |
| SOCIAL-08 | Basic | Edit or delete a post and manage tags from other people | Social app or browser, platform | |
| SOCIAL-09 | Basic | Restrict comments, hide keywords or reduce unwanted recommendations | Social app or browser, platform | |
| SOCIAL-10 | Basic | Mute, unfollow, block or report an account | Social app or browser, platform | |
| SOCIAL-11 | Basic | Review profile visibility and download personal data | Social app or browser, platform | |
| SOCIAL-12 | Basic | Deactivate or delete an account and understand the waiting period | Social app or browser, platform | |
| SOCIAL-13 | Advanced | Schedule posts and switch between personal and organization identities | Social app or browser, platform | |
| SOCIAL-14 | Advanced | Broadcast live video with chat and monitor audience feedback | Streaming app, media devices, platform | |
| SOCIAL-15 | Advanced | Manage channel moderators, captions and replay availability | Social app or browser, platform | |
| SOCIAL-16 | Advanced | Publish a blog, newsletter or podcast and distribute it by feed | Publishing app, hosting service | |

[Back to the task index](#find-a-task)

## Networks and other devices

Local and remote examples draw on [GNOME networking](https://help.gnome.org/gnome-help/net-manual.html),
[Nextcloud file access](https://docs.nextcloud.com/server/stable/user_manual/en/files/access_webdav.html),
[Syncthing's synchronization model](https://docs.syncthing.net/users/syncing.html),
[Remote Desktop](https://support.microsoft.com/en-us/windows/experience/connectivity-networking/how-to-use-remote-desktop)
and [OpenSSH](https://www.openssh.org/). The rows about which computer keeps
a file or finishes a job also draw on the [Console service contracts](os_contracts.md#one-library-across-computers).

### Getting online

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| NET-01 | Basic | See available Wi-Fi networks, signal strength and connection status | OS network settings, network service | |
| NET-02 | Basic | Join a network with a password or shared QR code | OS network settings, network service | |
| NET-03 | Basic | Sign in through a hotel, school or airport captive portal | Network service, browser | |
| NET-04 | Basic | Reconnect automatically and change the preferred network | OS network settings, network service | |
| NET-05 | Basic | Forget a saved network and stop automatic connections | OS network settings, network service | |
| NET-06 | Basic | Share saved Wi-Fi details with a guest after approval | Network settings, OS unlock | |
| NET-07 | Basic | Use a wired connection through a port, adapter or dock | OS network settings, network service | |
| NET-08 | Basic | Switch between wired, wireless and mobile connections | OS network settings, network service | |
| NET-09 | Basic | Disconnect radios together in airplane mode and enable individual ones | OS network settings, network service | |
| NET-10 | Basic | Tell local connectivity from actual internet access | OS network settings, network service | |
| NET-11 | Basic | See the current address, gateway, connection speed and data usage | OS network settings, network service | |
| NET-12 | Basic | Mark a network as metered and limit background transfers | OS network settings, network service | |
| NET-13 | Basic | Set public or private network visibility and sharing | Network settings, firewall | |
| NET-14 | Advanced | Join a hidden network by name | OS network settings, network service | |
| NET-15 | Advanced | Join an enterprise network with an identity and server certificate | Network service, credentials | |
| NET-16 | Advanced | Choose a private hardware address per network | OS network settings, network service | |
| NET-17 | Advanced | Check signal, channel and link quality while moving between access points | Network diagnostics, Wi-Fi | |

### Mobile data and sharing

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CELL-01 | Basic | Activate a physical SIM or download an eSIM profile | Mobile network settings, carrier | |
| CELL-02 | Basic | Switch data plans and enable or disable mobile data | Mobile network settings, carrier | |
| CELL-03 | Basic | Check roaming state and prevent unexpected roaming use | Mobile network settings, carrier | |
| CELL-04 | Basic | See data usage by app and set billing-cycle warnings | Mobile network settings, carrier | |
| CELL-05 | Basic | Choose which apps may use data in the background | Mobile network settings, carrier | |
| CELL-06 | Basic | Share an internet connection with a password-protected Wi-Fi hotspot | Hotspot service, Wi-Fi | |
| CELL-07 | Basic | Review connected clients and turn the hotspot off automatically | Hotspot service | |
| CELL-08 | Basic | Tether a computer by USB or Bluetooth | Phone, computer network service | |
| CELL-09 | Advanced | Choose a preferred cellular network generation or operator | Mobile network settings, carrier | |
| CELL-10 | Advanced | Configure a provider access point for mobile data | Mobile network settings, carrier | |
| CELL-11 | Advanced | Use a satellite connection for supported messages outside cellular coverage | Satellite-capable device, provider | |

### Network configuration and diagnosis

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| ROUTE-01 | Basic | Connect to a home or work VPN and see whether it is active | VPN client, remote gateway | |
| ROUTE-02 | Basic | Disconnect or switch VPN profiles without losing their settings | VPN client | |
| ROUTE-03 | Basic | Find out whether an outage affects one app, one network or the device | Network diagnostics | |
| ROUTE-04 | Basic | Check for a sign-in page, incorrect clock or unavailable name service | Network diagnostics, clock | |
| ROUTE-05 | Basic | Run a speed and latency check and see data cost | Diagnostics, measurement service | |
| ROUTE-06 | Advanced | Choose automatic addressing or enter static IPv4 and IPv6 settings | OS network service, settings | |
| ROUTE-07 | Advanced | Change DNS resolvers and search domains for a connection | OS network service, settings | |
| ROUTE-08 | Advanced | Set a proxy manually or use an organization configuration file | OS network service, settings | |
| ROUTE-09 | Advanced | Restrict traffic to a VPN or choose which destinations use it | VPN client, routing policy | |
| ROUTE-10 | Advanced | Choose which interface carries traffic when several are active | OS network service, settings | |
| ROUTE-11 | Advanced | Review firewall rules separately for local and public networks | Firewall settings | |
| ROUTE-12 | Advanced | Configure a bridge or virtual network for a guest machine | Network administration, virtualization | |
| ROUTE-13 | Advanced | Diagnose name resolution, packet loss and route problems to a chosen host | Network diagnostics | |
| ROUTE-14 | Advanced | View traffic totals and open connections by application | Network monitor, OS accounts | |
| ROUTE-15 | Advanced | Provide a local service by name on an isolated network | Local discovery, service host | |

### Bluetooth and nearby exchange

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PAIR-01 | Basic | Discover nearby headphones, speakers, keyboards and controllers | Bluetooth settings, accessory | |
| PAIR-02 | Basic | Confirm a matching pairing code or reject an unfamiliar device | Bluetooth settings, accessory | |
| PAIR-03 | Basic | Reconnect an accessory and choose which device has audio focus | Bluetooth settings, accessory | |
| PAIR-04 | Basic | View battery level, rename a device and identify connected accessories | Bluetooth settings, accessory | |
| PAIR-05 | Basic | Remove a pairing and prevent automatic reconnection | Bluetooth settings, accessory | |
| PAIR-06 | Basic | Choose call, media or contact sharing capabilities per device | Bluetooth settings, accessory | |
| PAIR-07 | Basic | Send a photo, URL or file to a nearby person without an internet connection | Nearby sharing, sender and receiver | |
| PAIR-08 | Basic | Limit discovery to contacts, a short window or no one | Nearby sharing, privacy settings | |
| PAIR-09 | Basic | Preview sender, item type, size and destination before accepting | Nearby sharing, file picker | |
| PAIR-10 | Basic | Decline a transfer or stop midway and see what was saved | Nearby sharing, storage | |
| PAIR-11 | Basic | Exchange information by scanning a code or tapping an NFC tag | Camera or NFC reader, link handler | |
| PAIR-12 | Advanced | Pair two computers and verify their identities on both screens | Device pairing, both computers | |
| PAIR-13 | Advanced | Grant a paired device access to a folder without exposing the entire account | Device permissions, file service | |
| PAIR-14 | Advanced | Review grants and remove a missing or retired computer | Device account, peer service | |

### Network files and links

[Nextcloud's sharing guide](https://docs.nextcloud.com/server/stable/user_manual/en/files/sharing.html)
illustrates the distinction between inviting a person and distributing a link.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SHARE-01 | Basic | Discover shared folders and storage appliances on the local network | File manager, network file service | |
| SHARE-02 | Basic | Connect to a share by server name or address and choose an account | File manager, network file service | |
| SHARE-03 | Basic | Browse and edit files on an SMB share from another computer | File manager, network file service | |
| SHARE-04 | Basic | Add a remote folder to favorites and reconnect it at sign-in | File manager, network file service | |
| SHARE-05 | Basic | Disconnect a share and forget stored credentials | File manager, network file service | |
| SHARE-06 | Basic | Share one folder with named users and choose read or write access | Sharing settings, file service | |
| SHARE-07 | Basic | See who can open an item through direct or inherited permissions | File sharing, access list | |
| SHARE-08 | Basic | Send a link with view, comment or edit rights | Sharing app, cloud service | |
| SHARE-09 | Basic | Require a password or set an expiry date on a link | Sharing app, cloud service | |
| SHARE-10 | Basic | Request access to a restricted file and notify its owner | Sharing app, owner account | |
| SHARE-11 | Basic | Remove a collaborator or revoke a link and explain what happens to downloaded copies | Sharing service, recipient | |
| SHARE-12 | Basic | Receive a large file through an upload link without exposing other files | File request service, browser | |
| SHARE-13 | Advanced | Mount a WebDAV or NFS folder as a local location | File manager, network file service | |
| SHARE-14 | Advanced | Exchange files with an authorized host over SFTP | File transfer client, remote host | |
| SHARE-15 | Advanced | Use a legacy FTP or FTPS site with visible transport protection status | File transfer client, server | |
| SHARE-16 | Advanced | Locate the user holding an editing lock and open a read-only copy | File manager, network file service | |
| SHARE-17 | Advanced | View sharing history and transfer ownership of a shared folder | File service, access management | |

### Synchronization and offline use

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SYNC-01 | Basic | Choose which folders and devices participate in sync | Sync service, file manager | |
| SYNC-02 | Basic | See whether an item is local, online only, waiting, current or in conflict | Sync service, file manager | |
| SYNC-03 | Basic | Fetch a remote file on demand and see which device has it | Sync service, file manager | |
| SYNC-04 | Basic | Keep a folder on this device for offline use and see space required | Sync service, file manager | |
| SYNC-05 | Basic | Check that the offline copy is complete before leaving the network | Sync service, file manager | |
| SYNC-06 | Basic | Free a local copy while keeping the remote original | Sync service, file manager | |
| SYNC-07 | Basic | Distinguish removing a download from deleting on every device | Sync service, file manager | |
| SYNC-08 | Basic | Create and edit files offline and publish changes after reconnecting | Sync service, file manager | |
| SYNC-09 | Basic | Compare two independently edited copies and keep or merge changes | Sync service, editor | |
| SYNC-10 | Basic | Recover a synchronized deletion or previous version | Sync service, version history | |
| SYNC-11 | Basic | Pause and resume sync on battery power or metered connections | Sync service, file manager | |
| SYNC-12 | Basic | See a failed file, its reason and how to resume the rest | Sync service, file manager | |
| SYNC-13 | Basic | Recover from a full remote quota without discarding local edits | Sync service, file manager | |
| SYNC-14 | Basic | Cancel an incoming transfer and see any retained partial data | Sync service, file manager | |
| SYNC-15 | Advanced | Sync directly between paired computers without cloud storage | Peer sync, both computers | |
| SYNC-16 | Advanced | Choose one-way publishing, receive-only mirroring or two-way editing | Sync settings, remote folder | |
| SYNC-17 | Advanced | Limit bandwidth, storage, schedules and excluded files | Sync settings | |
| SYNC-18 | Advanced | Keep a second complete copy on a chosen computer | Placement service, destination storage | |
| SYNC-19 | Advanced | Move the last required copy only after the destination accepts responsibility | Placement service, both computers | |
| SYNC-20 | Advanced | See what becomes unavailable before retiring a computer | Device manager, placement service | |
| SYNC-21 | Advanced | Ensure an offline device cannot publish stale edits after removal | Sync service, device permissions | |

### Continuity across devices

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| LINK-01 | Basic | Copy text on one device and paste it on another | OS continuity service, paired devices | |
| LINK-02 | Basic | Continue a document, article or draft on a different device | App state, continuity service | |
| LINK-03 | Basic | Move a media session to another screen at the current position | Media app, receiver | |
| LINK-04 | Basic | Mirror selected phone notifications and dismiss them from a computer | OS continuity service, paired devices | |
| LINK-05 | Basic | Read and reply to phone messages on a paired computer | Messaging app, phone link | |
| LINK-06 | Basic | Use a phone as a webcam, scanner or microphone | Device link, capture service | |
| LINK-07 | Basic | Find a nearby phone, watch, earbud or tag and play a sound | Device finder, accessory | |
| LINK-08 | Basic | Mirror a phone screen and control it from a computer | Screen sharing, paired phone | |
| LINK-09 | Basic | Use a tablet as an extra display or pen surface | Display service, tablet | |
| LINK-10 | Advanced | Share a keyboard and pointer across adjacent computers | Input sharing, device pairing | |
| LINK-11 | Advanced | Transfer a file by dragging it from one computer to another | Desktop, peer transfer | |
| LINK-12 | Advanced | Disable clipboard or notification sharing independently per device | OS continuity service, paired devices | |

### Remote access and assistance

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| REMOTE-01 | Basic | Accept a time-limited invitation to show a problem to a helper | Support app, local session | |
| REMOTE-02 | Basic | See who is connected and what they can see or control | Remote desktop client, host computer | |
| REMOTE-03 | Basic | Allow viewing first and grant keyboard and mouse control separately | Remote desktop client, host computer | |
| REMOTE-04 | Basic | End assistance locally and prevent reconnection with an expired code | Remote desktop client, host computer | |
| REMOTE-05 | Basic | Connect to an authorized home or work desktop and use its apps | Remote desktop client, host computer | |
| REMOTE-06 | Basic | Resize a remote session and choose which displays to use | Remote desktop client, host computer | |
| REMOTE-07 | Basic | Resume after a dropped connection and find the previous session | Remote desktop client, host computer | |
| REMOTE-08 | Basic | Choose whether sound, microphone, clipboard, printers and drives are shared | Remote desktop client, host computer | |
| REMOTE-09 | Basic | Disconnect while keeping work open or sign out remotely | Remote desktop client, host computer | |
| REMOTE-10 | Advanced | Start an authenticated terminal session over SSH | Terminal, SSH client and server | |
| REMOTE-11 | Advanced | Recognize a changed server identity before reconnecting | SSH or remote desktop client | |
| REMOTE-12 | Advanced | Restrict remote login to selected accounts and review access history | Remote access settings, host | |
| REMOTE-13 | Advanced | Wake a paired sleeping computer on a supported network | Power service, network adapter | |
| REMOTE-14 | Advanced | Run an application remotely in its own local window | Remote application service, desktop | |

### Work on another computer

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| JOB-01 | Advanced | Send a long render, build or conversion to a chosen machine | Job client, remote worker | |
| JOB-02 | Advanced | See expected input transfer, storage and compute cost before submission | Job client, remote worker | |
| JOB-03 | Advanced | Confirm which host accepted a job and obtain a receipt | Job client, remote worker | |
| JOB-04 | Advanced | Close the requesting laptop and check progress from a different device | Job client, remote worker | |
| JOB-05 | Advanced | See queued, running, paused, cancelled, failed and complete work separately | Job client, remote worker | |
| JOB-06 | Advanced | Change a job's priority or pause it during interactive use | Job client, remote worker | |
| JOB-07 | Advanced | Cancel remotely and see whether the worker acknowledged cancellation | Job client, remote worker | |
| JOB-08 | Advanced | Find the outcome of an interrupted submission before sending it again | Job client, remote worker | |
| JOB-09 | Advanced | Resume from a checkpoint after the worker restarts | Job client, remote worker | |
| JOB-10 | Advanced | Receive a completion alert and fetch the result to a chosen location | Job service, notifications, storage | |
| JOB-11 | Advanced | Expire access and remove temporary inputs and outputs after use | Job service, remote storage | |

### Automated exchanges

Examples include [HTTP requests](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/Overview)
and [webhooks](https://docs.github.com/en/webhooks/about-webhooks), which
let a service tell another system when something changes.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| AUTO-01 | Basic | Keep weather, scores or transport widgets current without opening the app | Widget, background refresh, data provider | |
| AUTO-02 | Basic | Receive a doorbell or package alert when the relevant app is closed | Device or courier, push service, OS | |
| AUTO-03 | Basic | Save incoming attachments from a chosen sender to a project folder | Mail rules, file service | |
| AUTO-04 | Basic | Have an order confirmation add a delivery or trip to a calendar | Mail integration, calendar | |
| AUTO-05 | Basic | See when an automatic import last succeeded and turn it off | App connections, activity history | |
| AUTO-06 | Advanced | Fetch a public dataset on a schedule and import only changed records | Scheduler, HTTP client, data service | |
| AUTO-07 | Advanced | Send new form submissions to another system through an API | Form service, integration, receiving app | |
| AUTO-08 | Advanced | Notify a chosen endpoint when a record changes and review webhook deliveries | Event source, webhook receiver | |
| AUTO-09 | Advanced | Keep a live dashboard updated over a persistent connection | WebSocket or event stream, dashboard | |
| AUTO-10 | Advanced | Subscribe to sensor readings through a message broker | Sensor, MQTT broker, subscriber | |
| AUTO-11 | Advanced | Buffer readings during an outage and see gaps after reconnection | Device queue, receiving service | |
| AUTO-12 | Advanced | Exchange files with a partner on a schedule and retain transfer receipts | Scheduler, transfer client, partner host | |
| AUTO-13 | Advanced | Restrict an integration to selected records and rotate its credentials | API provider, credential store | |
| AUTO-14 | Advanced | Respect a provider's request limits and stop retries at a chosen deadline | Integration scheduler, provider | |
| AUTO-15 | Advanced | Find failed deliveries and replay one without duplicating an accepted order | Delivery history, receiving app | |
| AUTO-16 | Advanced | Revoke a connection and stop queued exports before they leave the device | Integration permissions, outbound queue | |

### Connected spaces and appliances

The [Google Home device guide](https://support.google.com/googlehome/answer/7073578?hl=en)
gives examples of devices that people control from a phone.

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| HOME-01 | Basic | Discover and add a TV, speaker, light, thermostat or sensor | Home app, connected device | |
| HOME-02 | Basic | Name rooms and group devices for common controls | Home app, connected device | |
| HOME-03 | Basic | Cast a screen or presentation to a wireless display | OS casting, TV or projector | |
| HOME-04 | Basic | Play music in one room or synchronize several speakers | Media service, speakers | |
| HOME-05 | Basic | Adjust lighting and temperature by touch or voice | Home app, voice assistant | |
| HOME-06 | Basic | See a doorbell or camera feed and receive activity alerts | Camera app, notifications | |
| HOME-07 | Basic | Check whether a door is locked and confirm a remote unlock | Home app, lock, owner authentication | |
| HOME-08 | Basic | Distinguish an offline device from one that acknowledged a command | Home app, connected device | |
| HOME-09 | Basic | Share selected controls with family or a guest and remove access | Home account, permissions | |
| HOME-10 | Basic | Schedule a routine by time, arrival or sensor event | Automation service, home hub | |
| HOME-11 | Basic | Sync activity and notifications with a wearable | Wearable app, paired watch | |
| HOME-12 | Basic | Connect to a car for directions, hands-free calls and playback | Vehicle interface, paired phone | |
| HOME-13 | Advanced | Use local controls during an internet outage | Local hub, home devices | |
| HOME-14 | Advanced | Configure devices shared across ecosystems through Matter | Home controller, compatible accessory | |
| HOME-15 | Advanced | Inspect energy use and manage smart plugs or charging schedules | Energy app, meter or charger | |
| HOME-16 | Advanced | Manage device updates and reset ownership for a new resident | Home app, device firmware | |

[Back to the task index](#find-a-task)

## Everyday applications and creative work

Examples draw on [Docs Editors Help](https://support.google.com/docs/?hl=en),
[LibreOffice collaboration](https://help.libreoffice.org/latest/en-US/text/shared/guide/collab.html),
[Photos Help](https://support.google.com/photos/?hl=en),
[YouTube Help](https://support.google.com/youtube/?hl=en) and
[Valve's handheld gaming guidance](https://partner.steamgames.com/doc/steamhardware/recommendations).

### Personal organization and utilities

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TIME-01 | Basic | Set, label and snooze a repeating alarm | Clock app, OS time | |
| TIME-02 | Basic | Start multiple timers and see how much time is left | Clock app, OS time | |
| TIME-03 | Basic | Use a stopwatch and record laps | Clock app, OS time | |
| TIME-04 | Basic | Compare local times in different cities | Clock app, OS time | |
| TIME-05 | Basic | Check weather, hourly forecasts and severe weather alerts | Weather app, location or saved city | |
| TIME-06 | Basic | Do arithmetic and reuse a previous result | Calculator | |
| TIME-07 | Basic | Convert currencies, units and time zones | Conversion tool, rate provider | |
| TIME-08 | Basic | Write a quick note and find it later by text or tag | Notes app | |
| TIME-09 | Basic | Keep a checklist, mark items done and reorder priorities | Tasks app | |
| TIME-10 | Basic | Set reminders for a time, place or recurring activity | Reminders, location, notifications | |
| TIME-11 | Basic | Track routines, goals and time spent in apps | Activity tracker, OS usage data | |
| TIME-12 | Basic | Keep a private journal with photos and voice notes | Journal app, private storage | |
| TIME-13 | Basic | Look up a word, hear its pronunciation or translate a phrase | Dictionary, translation app | |
| TIME-14 | Basic | Use a flashlight, compass or level on supported hardware | Quick settings, sensors | |
| TIME-15 | Advanced | Use scientific, statistical or programmer calculations | Calculator | |
| TIME-16 | Advanced | Build a reusable shortcut that runs several app actions | OS automation, participating apps | |

### Writing and paperwork

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| DOC-01 | Basic | Start a letter, résumé or report from a template | Word processor | |
| DOC-02 | Basic | Format text, headings, lists and paragraphs | Word processor | |
| DOC-03 | Basic | Insert pictures, links, tables and page breaks | Word processor | |
| DOC-04 | Basic | Set margins, page numbers, headers and footers | Word processor | |
| DOC-05 | Basic | Check spelling, grammar, word count and readability | Word processor | |
| DOC-06 | Basic | Find and replace text throughout a document | Word processor | |
| DOC-07 | Basic | Recover earlier revisions and compare edits | Word processor | |
| DOC-08 | Basic | Open, edit and exchange documents in common office formats | Word processor | |
| DOC-09 | Basic | Export a fixed-layout PDF and check the printed result | Word processor | |
| DOC-10 | Basic | Read, search and annotate a local PDF | Document viewer | |
| DOC-11 | Basic | Rearrange pages, merge documents or split out selected pages | PDF editor | |
| DOC-12 | Basic | Complete a form, add a signature and send a copy | Document editor, sharing | |
| DOC-13 | Advanced | Create a table of contents, citations, footnotes and an index | Word processor | |
| DOC-14 | Advanced | Generate personalized letters and labels from a contact list | Word processor | |
| DOC-15 | Advanced | Remove hidden metadata and redact confidential text before publication | Document editor, PDF tools | |
| DOC-16 | Advanced | Apply a certificate-based signature and inspect signed revisions | Document app, credential service | |

### Spreadsheets and records

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| DATA-01 | Basic | Enter and format numbers, dates, percentages and currencies | Spreadsheet app | |
| DATA-02 | Basic | Track a budget, expenses or inventory with running totals | Spreadsheet app | |
| DATA-03 | Basic | Write formulas and fill them down a column | Spreadsheet app | |
| DATA-04 | Basic | Sort, filter and freeze headings while scrolling | Spreadsheet app | |
| DATA-05 | Basic | Import and export CSV with chosen delimiters and character encoding | Spreadsheet app | |
| DATA-06 | Basic | Create a chart from selected data and update it after edits | Spreadsheet app | |
| DATA-07 | Basic | Highlight overdue dates or unusual values automatically | Spreadsheet app | |
| DATA-08 | Basic | Validate entries with lists and protect formula cells | Spreadsheet app | |
| DATA-09 | Basic | Share selected sheets or export a printable range | Spreadsheet app | |
| DATA-10 | Advanced | Summarize large tables with pivot tables and lookups | Spreadsheet app | |
| DATA-11 | Advanced | Combine data from multiple sheets or online sources | Spreadsheet app | |
| DATA-12 | Advanced | Design a form and collect responses in a table | Forms service, spreadsheet | |
| DATA-13 | Advanced | Maintain related records and produce reports with a database | Database app | |

### Presentations and shared work

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TEAM-01 | Basic | Create slides from a theme with images, charts and video | Presentation app | |
| TEAM-02 | Basic | Rearrange slides and rehearse timing | Presentation app | |
| TEAM-03 | Basic | Present full screen while privately viewing notes | Presentation app, multiple displays | |
| TEAM-04 | Basic | Advance slides with a remote or phone | Presentation app, input device | |
| TEAM-05 | Basic | Share a slide deck or export a handout | Presentation app | |
| TEAM-06 | Basic | Write or draw together on a shared whiteboard | Whiteboard app, collaboration service | |
| TEAM-07 | Basic | Invite people to edit a document at the same time | Office app, sharing service | |
| TEAM-08 | Basic | See collaborators' cursors and changes as they happen | Collaborative editor | |
| TEAM-09 | Basic | Comment on a passage, mention a coworker and resolve the thread | Collaborative editor, notifications | |
| TEAM-10 | Basic | Suggest changes and accept or reject them individually | Document review | |
| TEAM-11 | Basic | Restore a previous shared version without losing the current one | Document history, storage | |
| TEAM-12 | Basic | Assign tasks, owners, due dates and dependencies on a project board | Project app | |
| TEAM-13 | Basic | Find a decision across team documents and discussions | Workspace search, access controls | |
| TEAM-14 | Advanced | Publish a read-only document or embed a live chart on a site | Publishing service, office app | |
| TEAM-15 | Advanced | Route a document through a review and approval process | Workflow service, document app | |

### Photography and pictures

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PHOTO-01 | Basic | Take a photo with a timer, flash or front camera | Camera app, camera | |
| PHOTO-02 | Basic | Choose focus, exposure, framing and zoom | Camera app, camera | |
| PHOTO-03 | Basic | Record a video and switch resolution or frame rate | Camera app, camera | |
| PHOTO-04 | Basic | Scan a code or extract text from a picture | Camera app, text recognition | |
| PHOTO-05 | Basic | Browse a timeline and group photos into albums | Photo library | |
| PHOTO-06 | Basic | Find an image by time, place, person or subject | Photo library, search | |
| PHOTO-07 | Basic | Favorite, hide or recover pictures and remove duplicates | Photo library | |
| PHOTO-08 | Basic | Crop, straighten, rotate and adjust light or color | Photo editor | |
| PHOTO-09 | Basic | Undo edits or return to the original photo | Photo editor, original storage | |
| PHOTO-10 | Basic | Resize or convert an image for a form or email | Image editor, export | |
| PHOTO-11 | Basic | Blur a face or remove location data before sharing | Photo editor, sharing | |
| PHOTO-12 | Basic | Back up camera photos automatically on Wi-Fi | Photo library, backup service | |
| PHOTO-13 | Basic | Share an album and let others contribute | Photo library, sharing service | |
| PHOTO-14 | Advanced | Capture and develop RAW images with a chosen color profile | Camera, photo editor | |
| PHOTO-15 | Advanced | Apply the same edits, naming or export settings to a batch | Photo editor | |
| PHOTO-16 | Advanced | Import from a tethered camera while shooting | Camera service, studio app | |

### Music, video and reading

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PLAY-01 | Basic | Open local music, videos and streams from a link | Media player, library | |
| PLAY-02 | Basic | Browse by artist, album, folder, series or genre | Media player, library | |
| PLAY-03 | Basic | Make playlists, reorder a queue, shuffle and repeat | Media player, library | |
| PLAY-04 | Basic | See artwork, lyrics, track details and chapters | Media player, library | |
| PLAY-05 | Basic | Resume a film, audiobook or podcast from the previous position | Media player, library | |
| PLAY-06 | Basic | Follow a podcast, download episodes and remove played ones | Media player, library | |
| PLAY-07 | Basic | Choose quality, subtitles, audio tracks and playback speed | Media player, library | |
| PLAY-08 | Basic | Load an external subtitle file and correct its timing | Media player, library | |
| PLAY-09 | Basic | Download music or video for a trip and see any expiry | Media app, subscription provider | |
| PLAY-10 | Basic | Choose a child profile and turn off automatic next episodes | Streaming service | |
| PLAY-11 | Basic | Watch live television or sports and replay an earlier segment | Streaming app, broadcaster | |
| PLAY-12 | Basic | Read an ebook or comic offline and reopen at the last page | Book reader, local library | |
| PLAY-13 | Basic | Change type size, spacing, page layout and reading colors | Book reader | |
| PLAY-14 | Basic | Highlight passages, bookmark pages and export annotations | Book reader | |
| PLAY-15 | Basic | Borrow and return a library ebook or audiobook | Library service, reader | |
| PLAY-16 | Advanced | Edit media tags and repair mismatched album or series information | Media player, library | |
| PLAY-17 | Advanced | Play media from a home server and transcode for another device | Media server, playback client | |
| PLAY-18 | Advanced | Adjust an equalizer, volume normalization and gapless playback | Player, audio service | |

### Drawing, audio and video production

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CREATE-01 | Basic | Sketch with brushes, shapes, layers and an eraser | Drawing app, pointer or pen | |
| CREATE-02 | Basic | Create a diagram, poster, invitation or social graphic | Layout or drawing app | |
| CREATE-03 | Basic | Record a voice memo, trim it and send it | Recorder, microphone, sharing | |
| CREATE-04 | Basic | Trim, join and reorder clips on a timeline | Video editor | |
| CREATE-05 | Basic | Add titles, captions, transitions and a voice-over | Video editor | |
| CREATE-06 | Basic | Choose export size, quality and format and monitor progress | Media exporter | |
| CREATE-07 | Basic | Cancel a long export while preserving the original project | Media exporter, project storage | |
| CREATE-08 | Basic | Record gameplay or a tutorial with webcam and commentary | Recorder, OS capture | |
| CREATE-09 | Advanced | Edit vector paths and export a scalable illustration | Vector editor | |
| CREATE-10 | Advanced | Record multiple instruments and mix tracks with effects | Audio workstation, audio interface | |
| CREATE-11 | Advanced | Play software instruments with an external MIDI keyboard | Music app, MIDI service | |
| CREATE-12 | Advanced | Synchronize several camera angles and correct color | Video editor, graphics service | |
| CREATE-13 | Advanced | Design and render a 3D model or animation | 3D app, graphics processor | |
| CREATE-14 | Advanced | Prepare a model for a 3D printer and monitor the print | Slicer, printer service | |
| CREATE-15 | Advanced | Stream a composed scene with overlays and separate audio sources | Broadcast app, streaming provider | |

### Gaming and handheld use

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| GAME-01 | Basic | Browse a library and check device compatibility, storage and input needs | Game launcher, game | |
| GAME-02 | Basic | Install, patch, move or remove a game and its optional content | Game launcher, game | |
| GAME-03 | Basic | Launch a game offline and see whether an account check is required | Game launcher, game | |
| GAME-04 | Basic | Navigate the launcher and enter text with a controller alone | Launcher, gamepad, on-screen keyboard | |
| GAME-05 | Basic | Pair, reorder and reconnect several controllers | OS input, gamepad settings | |
| GAME-06 | Basic | Remap buttons, adjust stick dead zones and change vibration | Controller profile, game | |
| GAME-07 | Basic | Switch between touch, controller, mouse and keyboard during play | Game, OS input | |
| GAME-08 | Basic | Pause, suspend and resume a game on a handheld | Session manager, game | |
| GAME-09 | Basic | Adjust resolution, graphics quality and frame rate cap | Game settings, graphics service | |
| GAME-10 | Basic | Keep text readable on a small screen and after docking | Game UI, display scaling | |
| GAME-11 | Basic | Save locally and choose between conflicting cloud saves | Game, save sync service | |
| GAME-12 | Basic | Invite friends, join matchmaking and see who is online | Game network, friends list | |
| GAME-13 | Basic | Use party voice chat, push to talk and player mute | Game chat, audio system | |
| GAME-14 | Basic | Play local multiplayer or split screen | Game, multiple controllers | |
| GAME-15 | Basic | Take a screenshot or save the last moments of play | Game overlay, capture service | |
| GAME-16 | Basic | Manage achievements, playtime and parental limits | Game account, family settings | |
| GAME-17 | Advanced | Tune per-game power, fan and refresh settings | Gaming profile, thermal service | |
| GAME-18 | Advanced | Monitor frame times, temperatures and battery draw during play | Performance overlay | |
| GAME-19 | Advanced | Use motion aiming and back buttons on a handheld | Controller service, game | |
| GAME-20 | Advanced | Stream a game from a home PC or cloud service | Remote play client, game host | |
| GAME-21 | Advanced | Manage mods, custom maps and their load order | Game, mod manager | |
| GAME-22 | Advanced | Connect a racing wheel, flight controls or adaptive controller | Input service, game | |
| GAME-23 | Advanced | Set up a headset, tracked controllers and a play boundary | Virtual reality runtime, game | |

[Back to the task index](#find-a-task)

## Life online

[Eurostat](https://ec.europa.eu/eurostat/en/web/interactive-publications/digitalisation-2026)
covers online shopping, public services, health and other activities.
The [World Bank Global Findex](https://www.worldbank.org/en/publication/globalfindex/report)
adds international context on payments and financial access. Examples of
individual workflows also draw on [Maps Help](https://support.google.com/maps/?hl=en)
and [Wallet Help](https://support.google.com/wallet/?hl=en).

In this section **Applies to** names the destination reached through an
app or browser and any other part particularly important to the task.

### Finding information

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| INFO-01 | Basic | Look up a fact, product, address or how-to guide | Search engine, browser | |
| INFO-02 | Basic | Search images, video, news and documents | Search engine, browser | |
| INFO-03 | Basic | Refine results by language, date, place or website | Search engine, browser | |
| INFO-04 | Basic | Look up a business and check hours, contact details and reviews | Search, local directory | |
| INFO-05 | Basic | Read news and compare reports from different publishers | News app or browser | |
| INFO-06 | Basic | Subscribe to topics, feeds, newsletters and breaking alerts | News service, notifications | |
| INFO-07 | Basic | Follow live weather, election results or sports scores | Live information service | |
| INFO-08 | Basic | Find instructions, recipes and repair videos and save them for later | Search, reading list | |
| INFO-09 | Basic | Ask a question on a forum and follow new replies | Community site | |
| INFO-10 | Basic | Translate a sign, conversation or menu while traveling | Translation app, camera or microphone | |
| INFO-11 | Basic | Ask a voice assistant for information or to set a reminder | Voice assistant, OS actions | |
| INFO-12 | Basic | Ask an AI assistant to explain, draft or summarize selected material | Assistant app or website | |
| INFO-13 | Basic | Open references behind a generated answer and compare with the original | Assistant, browser | |
| INFO-14 | Basic | Control conversation history and choose which files an assistant can read | Assistant settings, file picker | |
| INFO-15 | Advanced | Set alerts for new publications or changes to a page | Search alerts, monitoring service | |
| INFO-16 | Advanced | Search scholarly databases and export citations | Library portal, reference manager | |

### Shopping and deliveries

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| SHOP-01 | Basic | Compare products, availability, delivery dates and total cost | Shopping site or app | |
| SHOP-02 | Basic | Read reviews, filter options and check seller details | Shopping site or app | |
| SHOP-03 | Basic | Save a wish list or keep a cart across devices | Shopping site or app | |
| SHOP-04 | Basic | Choose a pickup location, delivery address and time | Shopping site or app | |
| SHOP-05 | Basic | Apply a discount, gift balance or loyalty card | Shopping site or app | |
| SHOP-06 | Basic | Check out as a guest or with a saved account | Shopping site or app | |
| SHOP-07 | Basic | Confirm payment and obtain an order number and receipt | Merchant, payment provider | |
| SHOP-08 | Basic | Find an order after an interrupted checkout before paying again | Merchant order history, bank | |
| SHOP-09 | Basic | Track a shipment and change delivery instructions | Courier, order tracking | |
| SHOP-10 | Basic | Cancel an order, arrange a return and follow a refund | Shopping site or app | |
| SHOP-11 | Basic | Open a return label or pickup code on a phone | Merchant, PDF viewer or wallet | |
| SHOP-12 | Basic | Order food or groceries and approve substitutions | Delivery app, store | |
| SHOP-13 | Basic | Contact support by text, voice or video and keep a ticket number | Customer support service | |
| SHOP-14 | Basic | Manage recurring orders, trial periods and subscription cancellation | Shopping site or app | |
| SHOP-15 | Advanced | List an item for sale, answer buyers and arrange shipping | Marketplace, seller tools | |
| SHOP-16 | Advanced | Manage stock, issue invoices and reconcile payouts | Merchant dashboard, accounting | |

### Banking, payments and wallets

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| MONEY-01 | Basic | Check balances and search pending and completed transactions | Bank or payment app, financial provider | |
| MONEY-02 | Basic | Download a statement or export transactions for a budget | Bank or payment app, financial provider | |
| MONEY-03 | Basic | Pay a bill by reference number or scanned code | Bank or payment app, financial provider | |
| MONEY-04 | Basic | Transfer money to a person and confirm recipient, amount and fees | Bank or payment app, financial provider | |
| MONEY-05 | Basic | Request a payment or split an expense with others | Bank or payment app, financial provider | |
| MONEY-06 | Basic | Receive a salary, benefit or remittance and see a receipt | Bank or payment app, financial provider | |
| MONEY-07 | Basic | Send money internationally and review the exchange rate | Bank or payment app, financial provider | |
| MONEY-08 | Basic | Pay a merchant by QR code or mobile money | Mobile wallet, merchant | |
| MONEY-09 | Basic | Pay contactlessly with a supported phone or watch | Wallet, NFC, payment provider | |
| MONEY-10 | Basic | Add, remove or choose a default payment method | Wallet, card issuer | |
| MONEY-11 | Basic | Approve or reject an online purchase on another device | Bank authentication, merchant | |
| MONEY-12 | Basic | Review recurring payments and change a standing order | Bank or payment app, financial provider | |
| MONEY-13 | Basic | Set spending alerts and freeze a missing card | Bank or payment app, financial provider | |
| MONEY-14 | Basic | Report a disputed payment and track the case | Bank or payment app, financial provider | |
| MONEY-15 | Basic | Check whether an interrupted transfer settled before retrying | Bank or payment app, financial provider | |
| MONEY-16 | Basic | Keep loyalty passes, coupons and tickets together | Wallet, issuing service | |
| MONEY-17 | Advanced | Deposit a check by photographing it where supported | Bank app, camera | |
| MONEY-18 | Advanced | Manage invoices, expenses and tax records for a business | Accounting app, bank feeds | |

### Maps, transport and travel

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TRIP-01 | Basic | Find the current position and search by address, place or coordinates | Maps app, route service | |
| TRIP-02 | Basic | Compare walking, cycling, driving and transit routes | Maps app, route service | |
| TRIP-03 | Basic | Choose an accessible route or avoid stairs, tolls or motorways | Maps app, route service | |
| TRIP-04 | Basic | Follow spoken or visual turn-by-turn directions | Navigation, location service | |
| TRIP-05 | Basic | Reroute around traffic, a missed turn or a disruption | Maps app, route service | |
| TRIP-06 | Basic | Check departures, live delays and the last connection home | Transit operator, map | |
| TRIP-07 | Basic | Download a map and navigate without mobile data | Maps app, local storage | |
| TRIP-08 | Basic | Save a place, parking location or multi-stop itinerary | Maps app, route service | |
| TRIP-09 | Basic | Share an estimated arrival or a meeting point | Maps app, messaging | |
| TRIP-10 | Basic | Book a ride, identify the vehicle and follow its arrival | Ride service, location | |
| TRIP-11 | Basic | Find and pay for parking, a shared bicycle or charging | Mobility provider, payments | |
| TRIP-12 | Basic | Compare and book transport or accommodation | Booking site, provider | |
| TRIP-13 | Basic | Check in online and choose a seat | Travel operator, browser or app | |
| TRIP-14 | Basic | Save a boarding pass or ticket and display its code offline | Travel app, wallet or local PDF | |
| TRIP-15 | Basic | Receive gate changes, cancellations and rebooking options | Travel operator, notifications | |
| TRIP-16 | Basic | Change or cancel a reservation and retain confirmation | Booking service, email | |
| TRIP-17 | Advanced | Plan an electric vehicle route around compatible charging points | Route planner, charging network | |
| TRIP-18 | Advanced | View indoor maps, terrain or satellite imagery and measure a distance | Maps app, route service | |

### Public services and identity

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| PUBLIC-01 | Basic | Find official information, eligibility rules and local office hours | Public service portal, browser | |
| PUBLIC-02 | Basic | Book, reschedule or cancel an appointment | Public service portal, browser | |
| PUBLIC-03 | Basic | Sign in with a government identity provider or approved app | Identity provider, browser | |
| PUBLIC-04 | Basic | Scan and upload proof of identity or residence | Camera or scanner, file picker, portal | |
| PUBLIC-05 | Basic | Save a long application and return with a reference number | Public service portal, browser | |
| PUBLIC-06 | Basic | Review a declaration, sign it and download proof of submission | Portal, signature service, PDF viewer | |
| PUBLIC-07 | Basic | File taxes, pay a fee and retrieve an assessment | Public service portal, browser | |
| PUBLIC-08 | Basic | Apply for benefits, permits, certificates or document renewal | Public service portal, browser | |
| PUBLIC-09 | Basic | Report a change of address and follow its processing status | Public service portal, browser | |
| PUBLIC-10 | Basic | Read official correspondence and download records | Secure mailbox, local storage | |
| PUBLIC-11 | Basic | Report a street problem with a photo and location | Municipal app, camera, maps | |
| PUBLIC-12 | Basic | Get local warnings, service interruptions and emergency information | Public alert service, notifications | |
| PUBLIC-13 | Advanced | Use an electronic identity card through a card reader | Identity software, browser, smart card | |
| PUBLIC-14 | Advanced | Act for a business or another person under delegated authority | Identity provider, public portal | |
| PUBLIC-15 | Advanced | Present selected attributes from a digital credential | Identity wallet, requesting service | |

### Health and caregiving

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| HEALTH-01 | Basic | Look up health information and check its publisher and date | Browser, health information site | |
| HEALTH-02 | Basic | Find a provider, book an appointment and receive reminders | Patient portal, health provider | |
| HEALTH-03 | Basic | Complete intake forms and upload previous records | Patient portal, health provider | |
| HEALTH-04 | Basic | Join a video consultation and send a follow-up message | Patient portal, meeting service | |
| HEALTH-05 | Basic | Retrieve results, visit summaries and referrals | Patient portal, health provider | |
| HEALTH-06 | Basic | Request a prescription refill and find a pharmacy | Patient portal, pharmacy | |
| HEALTH-07 | Basic | Set private medication or appointment reminders | Reminders, OS privacy settings | |
| HEALTH-08 | Basic | Track movement, sleep and other readings from a wearable | Health app, paired sensors | |
| HEALTH-09 | Basic | Review what each app may read or add to health records | Health data permissions | |
| HEALTH-10 | Basic | Show chosen emergency information while the device is locked | Emergency profile, lock screen | |
| HEALTH-11 | Basic | Submit an insurance claim with supporting documents | Insurance portal, files | |
| HEALTH-12 | Advanced | Manage appointments for a dependent through authorized access | Patient portal, delegated account | |
| HEALTH-13 | Advanced | Export selected records and share them with a chosen provider | Health app, sharing service | |

### School and learning

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| LEARN-01 | Basic | Join a course and find the syllabus, timetable and announcements | Learning platform, browser or app | |
| LEARN-02 | Basic | Download lesson material and read it on the way to class | Course site, offline storage | |
| LEARN-03 | Basic | Watch lectures with captions, transcripts and playback speed controls | Course player | |
| LEARN-04 | Basic | Attend live classes and participate by voice, chat or whiteboard | Meeting app, classroom | |
| LEARN-05 | Basic | Take notes linked to a reading or timestamp | Notes app, course materials | |
| LEARN-06 | Basic | Practice vocabulary, solve exercises and review mistakes | Learning platform, browser or app | |
| LEARN-07 | Basic | Complete a timed quiz and recover saved answers after a disconnect | Learning platform, browser or app | |
| LEARN-08 | Basic | Scan handwritten work or upload an assignment before a deadline | Scanner, file picker, course site | |
| LEARN-09 | Basic | Check submission time, feedback and grades | Learning platform, browser or app | |
| LEARN-10 | Basic | Discuss an assignment and work on a group project | Class forum, collaborative editor | |
| LEARN-11 | Basic | Access a digital library through a school account | Library, school identity provider | |
| LEARN-12 | Basic | View attendance, permission slips and messages from a teacher | Family portal, messaging | |
| LEARN-13 | Advanced | Create a course, grade submissions and return annotated work | Teacher tools, document viewer | |
| LEARN-14 | Advanced | Run an interactive lab or notebook remotely | Browser, learning environment | |
| LEARN-15 | Advanced | Request extra time or an accessible format for an assessment | Learning platform, accessibility settings | |

### Jobs and workplace services

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| WORK-01 | Basic | Search job listings and get alerts for matching openings | Employment service, email | |
| WORK-02 | Basic | Submit a résumé and cover letter and track applications | Hiring portal, file picker | |
| WORK-03 | Basic | Schedule an interview and test a meeting link | Calendar, meeting service | |
| WORK-04 | Basic | Sign in once to approved company services | Work identity provider, browser | |
| WORK-05 | Basic | Find internal policies, forms, training and directories | Intranet, search | |
| WORK-06 | Basic | Read shift assignments, record hours and request time off | Workforce scheduling | |
| WORK-07 | Basic | Review a payslip and update personal details | Employee portal | |
| WORK-08 | Basic | Submit receipts and check reimbursement status | Expenses app, camera | |
| WORK-09 | Basic | Open a help request and follow its resolution | Support portal | |
| WORK-10 | Basic | Talk to a customer and record a follow-up action | Business phone, customer records | |
| WORK-11 | Advanced | Scan inventory or delivery codes and collect a signature | Field app, scanner, touch input | |
| WORK-12 | Advanced | Take orders offline and reconcile them at the end of a shift | Point of sale, inventory service | |
| WORK-13 | Advanced | Manage queues, bookings and reminders for customers | Business scheduling, notifications | |

[Back to the task index](#find-a-task)

## Development and administration

Specialist workflows include collaborating through
[pull requests](https://docs.github.com/en/pull-requests/reference/pull-requests),
keeping data in [container volumes](https://docs.docker.com/engine/storage/volumes/),
and controlling [remote screen access](https://support.apple.com/en-gb/guide/mac-help/mh11848/mac).

### Command line and automation

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| TERM-01 | Advanced | Open terminal tabs, split panes and choose a working directory | Terminal, command shell | |
| TERM-02 | Advanced | Edit a command, recall history and complete file names | Terminal, command shell | |
| TERM-03 | Advanced | Configure environment variables, profiles and search paths | Terminal, command shell | |
| TERM-04 | Advanced | Find documentation for an installed command | Terminal, command shell | |
| TERM-05 | Advanced | Combine commands with pipes, redirect output and inspect exit status | Terminal, command shell | |
| TERM-06 | Advanced | Search and transform local files in batches | Terminal, command shell | |
| TERM-07 | Advanced | Start a background process and monitor, interrupt or stop it | Terminal, command shell | |
| TERM-08 | Advanced | Reconnect to a terminal session that survived a disconnect | Terminal multiplexer, session host | |
| TERM-09 | Advanced | Run a script on a schedule or in response to a file change | Automation service, scheduler | |
| TERM-10 | Advanced | Review the owner, output and failure of an unattended task | Task history, logging | |
| TERM-11 | Advanced | Set time, memory and disk limits for a long-running command | Process manager, resource controls | |
| TERM-12 | Advanced | Expose a selected credential to a job without placing it in shell history | Credential service, job runner | |

### Software development

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| CODE-01 | Advanced | Open a project, navigate symbols and search across sources | Editor, development tools | |
| CODE-02 | Advanced | Format, refactor and check code while editing | Editor, development tools | |
| CODE-03 | Advanced | Install a toolchain and select a version for a project | Toolchain manager | |
| CODE-04 | Advanced | Resolve dependencies and recreate a project environment | Package manager, project manifest | |
| CODE-05 | Advanced | Compile, run and debug a program with breakpoints | Editor, development tools | |
| CODE-06 | Advanced | Run a test suite and inspect failures and coverage | Editor, development tools | |
| CODE-07 | Advanced | Measure performance, allocations and resource leaks | Profiler, diagnostics | |
| CODE-08 | Advanced | Preview a local web service in a browser | Development server, browser | |
| CODE-09 | Advanced | Inspect an application's own API requests and responses | API client, service logs | |
| CODE-10 | Advanced | Clone a repository and inspect history and changes | Version control, repository host | |
| CODE-11 | Advanced | Branch, commit, push and reconcile conflicting edits | Version control | |
| CODE-12 | Advanced | File an issue, review a change and merge it after checks | Code hosting, review tools | |
| CODE-13 | Advanced | Run automated builds and collect logs and release packages | Build service, artifact storage | |
| CODE-14 | Advanced | Sign and distribute a release and publish update information | Release tools, package repository | |
| CODE-15 | Advanced | Build for a different processor or operating system | Cross compiler, build tools | |
| CODE-16 | Advanced | Deploy to a paired test device and view diagnostic output | Development tools, test device | |

### Virtual machines and hosted services

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| VM-01 | Advanced | Create a guest machine with chosen memory, processors and storage | Virtual machine manager | |
| VM-02 | Advanced | Boot installation media and switch between guest and host controls | Virtual machine manager | |
| VM-03 | Advanced | Take a snapshot and restore a previous guest state | Virtual machine manager | |
| VM-04 | Advanced | Choose which folders, devices and networks a guest may use | Virtual machine manager | |
| VM-05 | Advanced | Run isolated application containers from a selected image | Container runtime | |
| VM-06 | Advanced | Persist selected data across container replacement | Container runtime, volumes | |
| VM-07 | Advanced | Start a local database, application and worker as one project | Service orchestration | |
| VM-08 | Advanced | Publish a service to the local machine, a private group or the internet | Service host, network policy | |
| VM-09 | Advanced | Associate a domain name and renew a service certificate | DNS provider, service manager | |
| VM-10 | Advanced | Host a website, media library, shared workspace or game server | Hosting service, application | |
| VM-11 | Advanced | Schedule maintenance and notify connected users | Service manager, notifications | |
| VM-12 | Advanced | See service health and receive alerts for failures or capacity limits | Monitoring service | |
| VM-13 | Advanced | Move a workload and data to another host and roll back a failed deployment | Deployment tools, backup service | |

### Managed computers

| ID | Level | What a person wants to do | Applies to | Verification |
| --- | --- | --- | --- | --- |
| ADMIN-01 | Advanced | Inventory managed hardware, applications and versions | Device management, administrator console | |
| ADMIN-02 | Advanced | Create users, assign roles and remove access when a person leaves | Directory, identity service | |
| ADMIN-03 | Advanced | Distribute Wi-Fi, VPN, printer and certificate settings | Device management, administrator console | |
| ADMIN-04 | Advanced | Deploy required apps and remove outdated versions | Device management, administrator console | |
| ADMIN-05 | Advanced | Stage updates for a small group and pause a failing rollout | Device management, administrator console | |
| ADMIN-06 | Advanced | Schedule maintenance outside working hours and show restart deadlines | Device management, administrator console | |
| ADMIN-07 | Advanced | Require a lock method and encryption on managed devices | Device management, administrator console | |
| ADMIN-08 | Advanced | Separate company data from personal data on the same phone | Work profile, device management | |
| ADMIN-09 | Advanced | Remove only organization data when a personal device leaves management | Device management, administrator console | |
| ADMIN-10 | Advanced | Reset a classroom, kiosk or shared workstation between sessions | OS session manager, managed profile | |
| ADMIN-11 | Advanced | Provide a one-time support session with user-visible access | Support client, managed device | |
| ADMIN-12 | Advanced | Review administrator changes and export audit records | Administration, audit service | |
| ADMIN-13 | Advanced | Set retention periods and storage limits for shared resources | Storage administration | |
| ADMIN-14 | Advanced | Recover a failed workstation from a managed image | Recovery environment, deployment service | |
| ADMIN-15 | Advanced | Reassign or retire equipment and remove old device credentials | Inventory, identity service | |

[Back to the task index](#find-a-task)
