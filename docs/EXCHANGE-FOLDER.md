# Exchange folder (dragging files between laptop and VM)

What it is called in YorVM, where it is and how you find it. Proven on 12 November
2026 with Windows 11 in the VM on Windows 11 (NAT), in both directions.

## Names at a glance

| Where | Name |
|---|---|
| Setting of the VM | "Drag and drop files: exchange folder", tab "Display & sound" |
| Folder on the laptop | `exchange` (renamed from `uitwisselen` by v0.1.1 VMs on first start), in the folder of the VM |
| In the VM | shared folder "Exchange", as a network drive under "This PC" |
| In the card of a running VM | "Shared folders in the VM", line "Exchange" |
| In the code | `VmConfig.exchange`, module `exchange` (`core/src/exchange.rs`) |

On Windows the folder on the laptop is here:
`C:\Users\<you>\AppData\Roaming\YorVM\vms\<vm-id>\exchange`

## Using it

1. VM off. Settings, tab "Display & sound", tick "Drag and drop files: exchange
   folder", Save. The VM must have a NAT network card.
2. Start the VM. Drag files or folders from Explorer onto the YorVM window.
   While dragging a dotted frame appears; after releasing, a message follows.
   The files are copied (the original stays).
3. In the VM: open "This PC". The station "Exchange (\\10.0.2.2@port...)" is
   there, with the files in it. Files you create or change there also appear
   straight away in the `exchange` folder on the laptop.

## If the station is not there

Windows only mounts the shared folders at sign-in. If the station is not there
(for example because you just turned on the exchange folder):

1. Sign out and back in inside the VM, or restart Windows in the VM.
2. If that does not work: open a command prompt in the VM and run the line from
   the card "Shared folders in the VM" of YorVM, for "Exchange". It looks like this:
   `net use * "http://10.0.2.2:<port>/<token>/Exchange" /persistent:yes`

## Pitfalls (measured)

- Do not look for the folder under "Network" in Explorer. There you only see
  `10.0.2.2@port` and an error "No access". The folder is a network drive under
  "This PC", or via the `net use` line above.
- You do not need to turn on network discovery ("share files") in the VM.
- The setting can only be changed with the VM off. A new folder only becomes
  visible after signing in again in the VM (see above).
- Dragging an empty file works, but of course copies 0 bytes. Test with a file
  that has content.
- Folders and files that already exist are not overwritten; the new file gets
  the name `name (2).txt`.
- Symbolic links are not followed when dragging a folder.
- No NAT card (for example only a YorNet): then the folder cannot be reached;
  the card says so too.

## Proof (12 Nov. 2026)

- Dragging from laptop to VM: the file appeared in `exchange` on the laptop.
- Opened in Notepad in the VM (`test1.txt`), typed text there and saved: on the
  laptop the same `test1.txt` had 2 bytes (other direction).
- Created `terug.txt` in the VM: it appeared straight away in `exchange` on the laptop.
