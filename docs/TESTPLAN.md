# Test plan for a real computer

For anyone testing YorVM on a Windows laptop (x64 or ARM, such as Snapdragon) or a
Mac. You do not need to be able to program. Count on about an hour,
most of which is waiting.

## What you need

- The YorVM installer (from Yorben).
- A USB stick that you may use for a while.
- An Ubuntu ISO (free: ubuntu.com/download). For Windows 11: a
  Windows 11 ISO (microsoft.com/software-download/windows11). On an ARM laptop
  the ARM64 version of Windows 11.
- Internet (the app fetches the drivers for Windows VMs itself).

## Step 1: install

1. Install YorVM. On Windows: confirm the Windows window.
2. If the installer asks you to restart the computer: do so.
3. Open YorVM.

Note: did a yellow bar "Still to set up" appear at the top? If so, click
**Set up now** and note what happened.

## Step 2: Self-test (the most important part)

1. Click **Self-test** on the left.
2. Wait until the list is ready (about half a minute).
3. A file `YorVM-zelftest-<date>.txt` is now on your desktop.
   **Send that file on.** That is the most important part of the whole test.

What you see: OK = works, ! = works with a limit, FAIL = does not work.

## Step 3: Ubuntu with automatic installation

1. **+ New VM** > choose Linux, give the Ubuntu ISO.
2. Open "Automatic installation" and fill in a user name and password.
3. Create the VM and start it. You do not need to do anything until you see the
   sign-in screen (10 to 30 minutes).

| Check | Expected | Worked? |
|---|---|---|
| Installation runs without questions | yes | |
| Screen adapts when you make the window larger | yes | |
| Sound (play a video in Firefox) | you hear it | |
| Internet in the VM | works | |
| Mouse and keyboard | work | |

## Step 4: Windows 11

1. **+ New VM** > Windows 11, give the Windows ISO, fill in a name and password
   under "Automatic installation".
2. Start the VM and wait until you are on the Windows desktop.

| Check | Expected | Worked? |
|---|---|---|
| Installation without questions | yes | |
| In the VM: Start > type `tpm.msc` > Enter | "The TPM is ready for use", version 2.0 | |
| In the VM: Settings > System > About | Windows 11, no warning about the hardware | |
| Drivers: Device Manager in the VM | no yellow exclamation marks | |
| Network and sound in the VM | work | |

Does `tpm.msc` fail (no TPM)? Note what the Self-test said under "Virtual TPM".
That is exactly what we want to know.

## Step 5: USB stick

1. Plug in the USB stick.
2. Select the running Windows or Ubuntu VM > **USB** > tick the stick.
3. Windows (on the laptop itself) may ask for permission once: confirm.

| Check | Expected | Worked? |
|---|---|---|
| The stick appears in the VM | yes, within a few seconds | |
| Putting a file on it in the VM | works | |
| Untick it | the stick disappears from the VM and returns to the laptop | |
| Stop the VM with the stick still attached | the stick returns to the laptop | |

## Step 6: shared folder

1. VM off > **Settings** > **Shared folders** > add a folder
   (for example Documents).
2. Start the VM.

| Check | Expected | Worked? |
|---|---|---|
| Windows VM: the folder appears as a network drive in Explorer | yes | |
| Ubuntu VM: the folder is in `/mnt` | yes | |
| Create a file in the VM, visible on the laptop | yes | |

## Step 7: network

1. VM off > **Settings** > **Network** > set the card to **Bridged** and choose
   your Wi-Fi or cable.
2. Start the VM. Windows or macOS may ask for permission once.

| Check | Expected | Worked? |
|---|---|---|
| The VM gets an address from your own router (same range as the laptop) | yes | |
| Internet in the VM | works | |

And with **YorNet**: put two VMs on YorNet8. Can they ping each other?

## Step 8: snapshots and encryption

| Check | Expected | Worked? |
|---|---|---|
| Make a snapshot, change something, restore the snapshot | the change is gone | |
| New VM with "Encrypt" and a password; starting asks for the password | yes | |
| Wrong password | refused, with a clear message | |

## Sending back

Send on:

1. the file `YorVM-zelftest-...txt` from the desktop;
2. this test plan with the column "Worked?" filled in (yes / no / remark);
3. for an error: a screenshot of the error message (usually at the bottom right
   of YorVM).

Also mention the brand and model of the laptop (for example "Surface Laptop 7,
Snapdragon X Elite") and the version of Windows or macOS.
