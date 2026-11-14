//! Automatische installatie ("unattended", zoals Easy Install bij VMware):
//! gebruikersnaam en wachtwoord invullen, op Aanmaken klikken, klaar.
//!
//! - **Windows 10/11** (x64 en ARM64): `autounattend.xml` op een virtuele
//!   USB-stick. Schijf indelen, lokaal account, OOBE overslaan, TPM-controle
//!   overslaan als dat nodig is, WebDAV voor gedeelde mappen klaarzetten.
//! - **Ubuntu** (Server en Desktop, 22.04+): autoinstall via cloud-init. YorVM
//!   haalt kernel + initrd uit de ISO en start die rechtstreeks met
//!   `autoinstall`, zodat er niets bevestigd hoeft te worden.
//! - **Debian**: preseed, in de initrd gestopt (zoals Debian zelf aanraadt).
//!
//! Alles gebeurt alleen bij de eerste start vanaf de ISO. Bestanden met het
//! (gehashte of gecodeerde) wachtwoord worden daarna gewist.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::qemu::DirectKernel;
use crate::vm::{Arch, VmConfig};
use crate::{Error, Result};

/// Wat de gebruiker invult.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnattendedSetup {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub full_name: String,
    /// Computernaam (max. 15 tekens voor Windows).
    pub hostname: String,
    /// Regio-sleutel uit `regions()`, b.v. "nl-BE".
    #[serde(default = "default_region")]
    pub region: String,
    /// Windows-productsleutel; leeg = algemene installatiesleutel voor Pro
    /// (installeert, activeert niet: activeer later met je eigen sleutel).
    #[serde(default)]
    pub product_key: String,
    /// Debian: ook een desktopomgeving (GNOME) installeren.
    #[serde(default)]
    pub desktop: bool,
}

fn default_region() -> String {
    "nl-BE".into()
}

/// Taal, toetsenbord en tijdzone in de notatie van Linux en van Windows.
#[derive(Debug, Clone, Serialize)]
pub struct Region {
    pub key: &'static str,
    pub label: &'static str,
    linux_locale: &'static str,
    linux_keyboard: &'static str,
    timezone: &'static str,
    win_locale: &'static str,
    win_input: &'static str,
    win_timezone: &'static str,
}

pub fn regions() -> Vec<Region> {
    let r = |key, label, linux_locale, linux_keyboard, timezone, win_locale, win_input, win_timezone| Region {
        key, label, linux_locale, linux_keyboard, timezone, win_locale, win_input, win_timezone,
    };
    vec![
        r("nl-BE", "Nederlands (België), Belgisch toetsenbord", "nl_BE.UTF-8", "be", "Europe/Brussels", "nl-BE", "0813:00000813", "Romance Standard Time"),
        r("nl-NL", "Nederlands (Nederland), US-internationaal", "nl_NL.UTF-8", "us", "Europe/Amsterdam", "nl-NL", "0413:00020409", "W. Europe Standard Time"),
        r("fr-BE", "Français (Belgique), clavier belge", "fr_BE.UTF-8", "be", "Europe/Brussels", "fr-BE", "080c:0000080c", "Romance Standard Time"),
        r("fr-FR", "Français (France), AZERTY", "fr_FR.UTF-8", "fr", "Europe/Paris", "fr-FR", "040c:0000040c", "Romance Standard Time"),
        r("de-DE", "Deutsch (Deutschland), QWERTZ", "de_DE.UTF-8", "de", "Europe/Berlin", "de-DE", "0407:00000407", "W. Europe Standard Time"),
        r("en-GB", "English (UK)", "en_GB.UTF-8", "gb", "Europe/London", "en-GB", "0809:00000809", "GMT Standard Time"),
        r("en-US", "English (US)", "en_US.UTF-8", "us", "America/New_York", "en-US", "0409:00000409", "Eastern Standard Time"),
    ]
}

/// Algemene installatiesleutel voor Windows 10/11 Pro, door Microsoft
/// gepubliceerd ("KMS client setup keys"). Kiest alleen de editie; activeren
/// gebeurt met de eigen licentie van de gebruiker.
pub const WINDOWS_PRO_SETUP_KEY: &str = "W269N-WFGWX-YVC9B-4J6C9-T83GX";

impl UnattendedSetup {
    pub fn validate(&self) -> std::result::Result<(), String> {
        let u = &self.username;
        let user_ok = !u.is_empty()
            && u.len() <= 20
            && u.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !user_ok {
            return Err("gebruikersnaam: kleine letters, cijfers, - en _ (begint met een letter, max. 20)".into());
        }
        if ["root", "admin", "administrator", "guest", "gast"].contains(&u.as_str()) {
            return Err(format!("'{u}' is een gereserveerde naam"));
        }
        if self.password.chars().count() < 4 {
            return Err("wachtwoord: minstens 4 tekens".into());
        }
        if self.password.chars().any(|c| c.is_control()) {
            return Err("wachtwoord mag geen besturingstekens bevatten".into());
        }
        let h = &self.hostname;
        if h.is_empty() || h.len() > 15 || h.starts_with('-') || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("computernaam: letters, cijfers en -, max. 15 tekens".into());
        }
        if self.full_name.chars().any(|c| c.is_control()) {
            return Err("volledige naam bevat ongeldige tekens".into());
        }
        if !self.product_key.is_empty() {
            let k = &self.product_key;
            let ok = k.len() == 29 && k.split('-').count() == 5 && k.split('-').all(|p| p.len() == 5 && p.chars().all(|c| c.is_ascii_alphanumeric()));
            if !ok {
                return Err("productsleutel: vorm XXXXX-XXXXX-XXXXX-XXXXX-XXXXX".into());
            }
        }
        if !regions().iter().any(|r| r.key == self.region) {
            return Err("onbekende regio".into());
        }
        Ok(())
    }

    fn region(&self) -> Region {
        regions().into_iter().find(|r| r.key == self.region).unwrap_or_else(|| regions().remove(0))
    }

    fn full_name(&self) -> &str {
        if self.full_name.trim().is_empty() { &self.username } else { self.full_name.trim() }
    }
}

// ---------------------------------------------------------------------------
// ISO 9660 lezen (alleen wat nodig is: een bestand op pad vinden en kopiëren)
// ---------------------------------------------------------------------------

const SECTOR: u64 = 2048;

pub struct Iso {
    file: File,
    root: (u64, u64),
    joliet: bool,
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    lba: u64,
    size: u64,
    dir: bool,
}

impl Iso {
    pub fn open(path: &Path) -> Result<Iso> {
        let mut file = File::open(path)?;
        let mut primary = None;
        let mut joliet = None;
        for i in 16..64u64 {
            let mut vd = [0u8; 2048];
            file.seek(SeekFrom::Start(i * SECTOR))?;
            file.read_exact(&mut vd)?;
            if &vd[1..6] != b"CD001" {
                return Err(Error::Invalid("geen geldig ISO-bestand".into()));
            }
            let root = (le32(&vd[156 + 2..]) as u64, le32(&vd[156 + 10..]) as u64);
            match vd[0] {
                1 => primary = Some(root),
                // Joliet: lange namen met hoofd- en kleine letters (UCS-2)
                2 if vd[88] == b'%' && vd[89] == b'/' && matches!(vd[90], b'@' | b'C' | b'E') => joliet = Some(root),
                255 => break,
                _ => {}
            }
        }
        match (joliet, primary) {
            (Some(root), _) => Ok(Iso { file, root, joliet: true }),
            (None, Some(root)) => Ok(Iso { file, root, joliet: false }),
            _ => Err(Error::Invalid("ISO zonder bestandssysteem".into())),
        }
    }

    fn list(&mut self, (lba, size): (u64, u64)) -> Result<Vec<Entry>> {
        let size = size.min(16 << 20); // map van max. 16 MB: genoeg, en geen geheugenbom
        let mut buf = vec![0u8; size as usize];
        self.file.seek(SeekFrom::Start(lba * SECTOR))?;
        self.file.read_exact(&mut buf)?;
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < buf.len() {
            let len = buf[pos] as usize;
            if len == 0 {
                // Records lopen nooit over een sectorgrens: door naar de volgende.
                pos = (pos / SECTOR as usize + 1) * SECTOR as usize;
                continue;
            }
            if pos + len > buf.len() || len < 34 {
                break;
            }
            let r = &buf[pos..pos + len];
            let nlen = r[32] as usize;
            let raw = &r[33..(33 + nlen).min(len)];
            if !(nlen == 1 && (raw[0] == 0 || raw[0] == 1)) {
                let name = if self.joliet {
                    let u: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
                    String::from_utf16_lossy(&u)
                } else {
                    String::from_utf8_lossy(raw).into_owned()
                };
                let name = name.split(';').next().unwrap_or("").trim_end_matches('.').to_string();
                out.push(Entry { name, lba: le32(&r[2..]) as u64, size: le32(&r[10..]) as u64, dir: r[25] & 2 != 0 });
            }
            pos += len;
        }
        Ok(out)
    }

    fn find(&mut self, path: &str) -> Result<Option<Entry>> {
        let mut cur = Entry { name: String::new(), lba: self.root.0, size: self.root.1, dir: true };
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if !cur.dir {
                return Ok(None);
            }
            match self.list((cur.lba, cur.size))?.into_iter().find(|e| e.name.eq_ignore_ascii_case(part)) {
                Some(e) => cur = e,
                None => return Ok(None),
            }
        }
        Ok(Some(cur))
    }

    pub fn exists(&mut self, path: &str) -> bool {
        matches!(self.find(path), Ok(Some(_)))
    }

    /// Kopieer een bestand uit de ISO naar `dest`.
    pub fn extract(&mut self, path: &str, dest: &Path) -> Result<()> {
        let e = self.find(path)?.filter(|e| !e.dir).ok_or_else(|| Error::Invalid(format!("{path} niet gevonden in de ISO")))?;
        self.file.seek(SeekFrom::Start(e.lba * SECTOR))?;
        let mut out = File::create(dest)?;
        std::io::copy(&mut (&mut self.file).take(e.size), &mut out)?;
        Ok(())
    }

    pub fn read_small(&mut self, path: &str) -> Option<Vec<u8>> {
        let e = self.find(path).ok()??;
        if e.dir || e.size > 1 << 20 {
            return None;
        }
        let mut buf = vec![0u8; e.size as usize];
        self.file.seek(SeekFrom::Start(e.lba * SECTOR)).ok()?;
        self.file.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Welk installatieprogramma zit er op de ISO?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Installer {
    Windows,
    Ubuntu,
    Debian,
}

pub fn detect(iso: &Path) -> Result<Option<Installer>> {
    let mut i = Iso::open(iso)?;
    Ok(if i.exists("sources/install.wim") || i.exists("sources/install.esd") || i.exists("sources/boot.wim") {
        Some(Installer::Windows)
    } else if i.exists("casper/vmlinuz") && (i.exists("casper/initrd") || i.exists("casper/initrd.gz")) {
        Some(Installer::Ubuntu)
    } else if i.exists("install.amd/vmlinuz") || i.exists("install.a64/vmlinuz") {
        Some(Installer::Debian)
    } else {
        None
    })
}

// ---------------------------------------------------------------------------
// Bestanden maken
// ---------------------------------------------------------------------------

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Windows codeert wachtwoorden in antwoordbestanden als base64(UTF-16LE(wachtwoord + "Password")).
/// Geen echte beveiliging (het bestand wordt na de installatie gewist), wel geen platte tekst.
fn win_password(pw: &str) -> String {
    let bytes: Vec<u8> = format!("{pw}Password").encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    base64(&bytes)
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// UI-taal van de Windows-ISO (uit sources/lang.ini), b.v. "nl-NL".
fn windows_ui_language(iso: &mut Iso) -> String {
    let text = iso.read_small("sources/lang.ini").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    text.lines()
        .skip_while(|l| !l.trim().eq_ignore_ascii_case("[Available UI Languages]"))
        .skip(1)
        .find_map(|l| l.split('=').next().map(str::trim).filter(|s| s.len() >= 5 && s.contains('-')).map(String::from))
        .unwrap_or_else(|| "en-US".into())
}

pub fn windows_xml(setup: &UnattendedSetup, vm: &VmConfig, ui_language: &str) -> String {
    let r = setup.region();
    let arch = if vm.arch == Arch::Aarch64 { "arm64" } else { "amd64" };
    let comp = |name: &str, body: &str| {
        format!(
            r#"    <component name="{name}" processorArchitecture="{arch}" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
{body}    </component>
"#
        )
    };
    let intl = format!(
        "      <InputLocale>{}</InputLocale>\n      <SystemLocale>{}</SystemLocale>\n      <UILanguage>{}</UILanguage>\n      <UserLocale>{}</UserLocale>\n",
        r.win_input, r.win_locale, xml(ui_language), r.win_locale
    );
    let (partitions, modify, target) = if vm.uses_uefi() {
        (
            r#"            <CreatePartition wcm:action="add"><Order>1</Order><Type>EFI</Type><Size>260</Size></CreatePartition>
            <CreatePartition wcm:action="add"><Order>2</Order><Type>MSR</Type><Size>16</Size></CreatePartition>
            <CreatePartition wcm:action="add"><Order>3</Order><Type>Primary</Type><Extend>true</Extend></CreatePartition>
"#,
            r#"            <ModifyPartition wcm:action="add"><Order>1</Order><PartitionID>1</PartitionID><Format>FAT32</Format><Label>System</Label></ModifyPartition>
            <ModifyPartition wcm:action="add"><Order>2</Order><PartitionID>3</PartitionID><Format>NTFS</Format><Label>Windows</Label><Letter>C</Letter></ModifyPartition>
"#,
            3,
        )
    } else {
        (
            r#"            <CreatePartition wcm:action="add"><Order>1</Order><Type>Primary</Type><Extend>true</Extend></CreatePartition>
"#,
            r#"            <ModifyPartition wcm:action="add"><Order>1</Order><PartitionID>1</PartitionID><Format>NTFS</Format><Label>Windows</Label><Letter>C</Letter><Active>true</Active></ModifyPartition>
"#,
            1,
        )
    };
    let key = if setup.product_key.is_empty() { WINDOWS_PRO_SETUP_KEY } else { &setup.product_key };
    let lab = |n: u8, v: &str| {
        format!(r#"        <RunSynchronousCommand wcm:action="add"><Order>{n}</Order><Path>reg add HKLM\SYSTEM\Setup\LabConfig /v {v} /t REG_DWORD /d 1 /f</Path></RunSynchronousCommand>
"#)
    };
    let setup_body = format!(
        r#"      <RunSynchronous>
{}{}{}      </RunSynchronous>
      <DiskConfiguration>
        <Disk wcm:action="add">
          <DiskID>0</DiskID>
          <WillWipeDisk>true</WillWipeDisk>
          <CreatePartitions>
{partitions}          </CreatePartitions>
          <ModifyPartitions>
{modify}          </ModifyPartitions>
        </Disk>
      </DiskConfiguration>
      <ImageInstall><OSImage><InstallTo><DiskID>0</DiskID><PartitionID>{target}</PartitionID></InstallTo></OSImage></ImageInstall>
      <UserData>
        <ProductKey><Key>{}</Key><WillShowUI>OnError</WillShowUI></ProductKey>
        <AcceptEula>true</AcceptEula>
        <FullName>{}</FullName>
      </UserData>
"#,
        lab(1, "BypassTPMCheck"),
        lab(2, "BypassSecureBootCheck"),
        lab(3, "BypassRAMCheck"),
        xml(key),
        xml(setup.full_name()),
    );
    let pw = win_password(&setup.password);
    let user = xml(&setup.username);
    let cmd = |n: u8, c: &str, d: &str| {
        format!("          <SynchronousCommand wcm:action=\"add\"><Order>{n}</Order><CommandLine>{}</CommandLine><Description>{}</Description></SynchronousCommand>\n", xml(c), xml(d))
    };
    let oobe_shell = format!(
        r#"      <OOBE>
        <HideEULAPage>true</HideEULAPage>
        <HideOEMRegistrationScreen>true</HideOEMRegistrationScreen>
        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
        <ProtectYourPC>3</ProtectYourPC>
      </OOBE>
      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Name>{user}</Name>
            <DisplayName>{}</DisplayName>
            <Group>Administrators</Group>
            <Password><Value>{pw}</Value><PlainText>false</PlainText></Password>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>
      <AutoLogon>
        <Username>{user}</Username>
        <Enabled>true</Enabled>
        <LogonCount>1</LogonCount>
        <Password><Value>{pw}</Value><PlainText>false</PlainText></Password>
      </AutoLogon>
      <FirstLogonCommands>
{}{}{}{}      </FirstLogonCommands>
"#,
        xml(setup.full_name()),
        cmd(1, r"reg add HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f", "Gedeelde mappen van YorVM: grote bestanden toestaan"),
        cmd(2, "sc config WebClient start= auto", "Gedeelde mappen van YorVM: WebDAV-dienst automatisch"),
        cmd(3, "net start WebClient", "WebDAV-dienst starten"),
        cmd(4, &crate::guest::windows_first_logon_command(), "YorVM: drivers installeren en gedeelde mappen koppelen"),
    );
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!-- Gemaakt door YorVM voor een automatische installatie. Wordt na de installatie gewist. -->
<unattend xmlns="urn:schemas-microsoft-com:unattend" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
  <settings pass="windowsPE">
{}{}  </settings>
  <settings pass="specialize">
{}{}  </settings>
  <settings pass="oobeSystem">
{}{}  </settings>
</unattend>
"#,
        comp("Microsoft-Windows-International-Core-WinPE", &format!("      <SetupUILanguage><UILanguage>{}</UILanguage></SetupUILanguage>\n{intl}", xml(ui_language))),
        comp("Microsoft-Windows-Setup", &setup_body),
        comp("Microsoft-Windows-Shell-Setup", &format!("      <ComputerName>{}</ComputerName>\n      <TimeZone>{}</TimeZone>\n", xml(&setup.hostname), r.win_timezone)),
        comp(
            "Microsoft-Windows-Deployment",
            "      <RunSynchronous>\n        <RunSynchronousCommand wcm:action=\"add\"><Order>1</Order><Path>reg add HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\OOBE /v BypassNRO /t REG_DWORD /d 1 /f</Path></RunSynchronousCommand>\n      </RunSynchronous>\n"
        ),
        comp("Microsoft-Windows-International-Core", &intl),
        comp("Microsoft-Windows-Shell-Setup", &oobe_shell),
    )
}

/// Antwoordbestand voor een Windows-installatie die de gebruiker zelf doorloopt
/// (gewoon Starten met een ISO). Het bevat nooit accounts of instellingen die
/// de installatie overnemen, alleen:
/// - altijd: `FirstLogonCommands`, zodat na de eerste aanmelding vanzelf de
///   drivers (virtio-win, SPICE-agent) worden geïnstalleerd en de gedeelde
///   mappen worden gekoppeld; Windows bewaart het bestand tijdens de
///   installatie, ook als de gebruiker het account zelf aanmaakt;
/// - met `bypass`: het overslaan van de TPM-, Secure Boot- en RAM-controle van
///   Windows 11 (alleen als de VM die niet kan bieden).
pub fn manual_windows_xml(bypass: bool) -> String {
    const NS: &str = r#"xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State""#;
    let comp = |name: &str, arch: &str, body: &str| {
        format!(
            "    <component name=\"{name}\" processorArchitecture=\"{arch}\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\" {NS}>\n{body}    </component>\n"
        )
    };
    let reg = |n: u8, v: &str| {
        format!("        <RunSynchronousCommand wcm:action=\"add\"><Order>{n}</Order><Path>reg add HKLM\\SYSTEM\\Setup\\LabConfig /v {v} /t REG_DWORD /d 1 /f</Path></RunSynchronousCommand>\n")
    };
    let cmd = |n: u8, c: &str, d: &str| {
        format!("        <SynchronousCommand wcm:action=\"add\"><Order>{n}</Order><CommandLine>{}</CommandLine><Description>{}</Description></SynchronousCommand>\n", xml(c), xml(d))
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">\n");
    if bypass {
        let body = format!(
            "      <RunSynchronous>\n{}{}{}      </RunSynchronous>\n",
            reg(1, "BypassTPMCheck"),
            reg(2, "BypassSecureBootCheck"),
            reg(3, "BypassRAMCheck")
        );
        out.push_str("  <settings pass=\"windowsPE\">\n");
        out.push_str(&comp("Microsoft-Windows-Setup", "amd64", &body));
        out.push_str(&comp("Microsoft-Windows-Setup", "arm64", &body));
        out.push_str("  </settings>\n");
    }
    let first = format!(
        "      <FirstLogonCommands>\n{}{}{}{}      </FirstLogonCommands>\n",
        cmd(1, r"reg add HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f", "Gedeelde mappen van YorVM: grote bestanden toestaan"),
        cmd(2, "sc config WebClient start= auto", "Gedeelde mappen van YorVM: WebDAV-dienst automatisch"),
        cmd(3, "net start WebClient", "WebDAV-dienst starten"),
        cmd(4, &crate::guest::windows_first_logon_command(), "YorVM: drivers installeren en gedeelde mappen koppelen"),
    );
    out.push_str("  <settings pass=\"oobeSystem\">\n");
    out.push_str(&comp("Microsoft-Windows-Shell-Setup", "amd64", &first));
    out.push_str(&comp("Microsoft-Windows-Shell-Setup", "arm64", &first));
    out.push_str("  </settings>\n</unattend>\n");
    out
}

/// SHA-512-crypt-hash ("$6$...") zoals Linux die in /etc/shadow gebruikt.
pub fn crypt_password(pw: &str) -> String {
    use sha_crypt::{PasswordHasher, ShaCrypt};
    let mut salt = [0u8; 12];
    getrandom::fill(&mut salt).expect("geen willekeurige getallen van het OS");
    ShaCrypt::SHA512.hash_password_with_salt(pw.as_bytes(), &salt).expect("hash").to_string()
}

fn yaml(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn ubuntu_user_data(setup: &UnattendedSetup) -> String {
    let r = setup.region();
    format!(
        "#cloud-config\n# Gemaakt door YorVM. Wordt na de installatie gewist.\nautoinstall:\n  version: 1\n  locale: {}\n  keyboard:\n    layout: {}\n  timezone: {}\n  identity:\n    hostname: {}\n    username: {}\n    realname: {}\n    password: {}\n  ssh:\n    install-server: true\n    allow-pw: true\n  storage:\n    layout:\n      name: direct\n  packages:\n    - spice-vdagent\n    - qemu-guest-agent\n    - davfs2\n  user-data:\n    write_files:\n      - path: /usr/local/sbin/yorvm-shares\n        permissions: '0755'\n        encoding: b64\n        content: {}\n      - path: /etc/systemd/system/yorvm-shares.service\n        encoding: b64\n        content: {}\n    runcmd:\n      - [systemctl, enable, --now, yorvm-shares.service]\n  shutdown: reboot\n",
        r.linux_locale,
        r.linux_keyboard,
        r.timezone,
        yaml(&setup.hostname),
        yaml(&setup.username),
        yaml(setup.full_name()),
        yaml(&crypt_password(&setup.password)),
        base64(crate::guest::LINUX_SHARES_SH.as_bytes()),
        base64(crate::guest::LINUX_SHARES_SERVICE.as_bytes()),
    )
}

pub fn debian_preseed(setup: &UnattendedSetup) -> String {
    let r = setup.region();
    let one_line = |s: &str| s.replace(['\n', '\r'], " ");
    let tasks = if setup.desktop { "standard, ssh-server, desktop, gnome-desktop" } else { "standard, ssh-server" };
    format!(
        r#"# Gemaakt door YorVM. Wordt na de installatie gewist.
d-i debian-installer/locale string {locale}
d-i keyboard-configuration/xkb-keymap select {kb}
d-i keyboard-configuration/layoutcode string {kb}
d-i keyboard-configuration/variantcode string
d-i netcfg/choose_interface select auto
d-i netcfg/get_hostname string {host}
d-i netcfg/get_domain string local
d-i netcfg/hostname string {host}
d-i mirror/country string manual
d-i mirror/http/hostname string deb.debian.org
d-i mirror/http/directory string /debian
d-i mirror/http/proxy string
d-i passwd/root-login boolean false
d-i passwd/user-fullname string {full}
d-i passwd/username string {user}
d-i passwd/user-password-crypted password {hash}
d-i clock-setup/utc boolean true
d-i time/zone string {tz}
d-i partman/early_command string {disk_cmd}
d-i partman-auto/method string regular
d-i partman-auto/choose_recipe select atomic
d-i partman-partitioning/confirm_write_new_label boolean true
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true
d-i partman-efi/non_efi_system boolean true
d-i apt-setup/cdrom/set-first boolean false
d-i apt-setup/disable-cdrom-entries boolean true
tasksel tasksel/first multiselect {tasks}
d-i pkgsel/include string spice-vdagent qemu-guest-agent davfs2
popularity-contest popularity-contest/participate boolean false
d-i grub-installer/only_debian boolean true
d-i grub-installer/bootdev string default
d-i finish-install/reboot_in_progress note
d-i preseed/late_command string in-target sh -c 'echo {shares_sh} | base64 -d > /usr/local/sbin/yorvm-shares && chmod 755 /usr/local/sbin/yorvm-shares && echo {shares_unit} | base64 -d > /etc/systemd/system/yorvm-shares.service && systemctl enable yorvm-shares.service && printf "XKBMODEL=pc105\\nXKBLAYOUT={kb}\\nXKBVARIANT=\\nXKBOPTIONS=\\nBACKSPACE=guess\\n" > /etc/default/keyboard'
"#,
        locale = r.linux_locale,
        kb = r.linux_keyboard,
        host = setup.hostname,
        full = one_line(setup.full_name()),
        user = setup.username,
        hash = crypt_password(&setup.password),
        tz = r.timezone,
        shares_sh = base64(crate::guest::LINUX_SHARES_SH.as_bytes()),
        shares_unit = base64(crate::guest::LINUX_SHARES_SERVICE.as_bytes()),
        disk_cmd = DEBIAN_DISK_CMD,
    )
}

/// Kiest in het Debian-installatieprogramma de echte schijf: de eerste die niet
/// via USB hangt. Het antwoordbestand zit als USB-stick in de VM en heet daar
/// vaak /dev/sda; "default" koos die stick voor GRUB (F38).
const DEBIAN_DISK_CMD: &str = "DISK=$(for d in $(list-devices disk); do readlink -f /sys/block/${d#/dev/} | grep -q /usb || { echo $d; break; }; done); \
[ -n \"$DISK\" ] && debconf-set partman-auto/disk \"$DISK\" && debconf-set grub-installer/bootdev \"$DISK\"";

/// Minimale cpio (newc) met één bestand, om aan een initrd vast te hangen.
fn cpio_with(name: &str, data: &[u8]) -> Vec<u8> {
    fn entry(out: &mut Vec<u8>, name: &str, mode: u32, data: &[u8]) {
        let hdr = format!(
            "070701{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}",
            1, mode, 0, 0, 1, 0, data.len(), 0, 0, 0, 0, name.len() + 1, 0
        );
        out.extend_from_slice(hdr.as_bytes());
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    let mut out = Vec::new();
    entry(&mut out, name, 0o100644, data);
    entry(&mut out, "TRAILER!!!", 0, &[]);
    out
}

/// Wat er bij de eerste start bij moet komen.
pub struct Prepared {
    /// Map die als virtuele USB-stick (label CIDATA) aan de VM gaat.
    pub media_dir: PathBuf,
    pub kernel: Option<DirectKernel>,
}

/// Maak alles klaar in `<vm>/install` en `<vm>/unattend`.
pub fn prepare(vm: &VmConfig, vm_dir: &Path, setup: &UnattendedSetup) -> Result<Installer> {
    setup.validate().map_err(Error::Invalid)?;
    let iso_path = vm.iso.as_ref().ok_or_else(|| Error::Invalid("automatische installatie vereist een ISO".into()))?;
    let kind = detect(iso_path)?.ok_or_else(|| {
        Error::Invalid("deze ISO wordt (nog) niet herkend voor automatische installatie. Ondersteund: Windows 10/11, Ubuntu 22.04+ en Debian".into())
    })?;
    if kind == Installer::Windows && !vm.windows_guest {
        return Err(Error::Invalid("dit is een Windows-ISO: kies een Windows-type voor deze VM".into()));
    }
    let media = vm_dir.join("unattend");
    let install = vm_dir.join("install");
    let _ = std::fs::remove_dir_all(&media);
    let _ = std::fs::remove_dir_all(&install);
    std::fs::create_dir_all(&media)?;
    let mut iso = Iso::open(iso_path)?;
    match kind {
        Installer::Windows => {
            let ui = windows_ui_language(&mut iso);
            std::fs::write(media.join("autounattend.xml"), windows_xml(setup, vm, &ui))?;
        }
        Installer::Ubuntu => {
            std::fs::create_dir_all(&install)?;
            std::fs::write(media.join("user-data"), ubuntu_user_data(setup))?;
            std::fs::write(media.join("meta-data"), format!("instance-id: yorvm-{}\nlocal-hostname: {}\n", vm.id, setup.hostname))?;
            iso.extract("casper/vmlinuz", &install.join("vmlinuz"))?;
            let initrd = if iso.exists("casper/initrd") { "casper/initrd" } else { "casper/initrd.gz" };
            iso.extract(initrd, &install.join("initrd"))?;
            std::fs::write(install.join("append"), "autoinstall ds=nocloud quiet ---")?;
        }
        Installer::Debian => {
            std::fs::create_dir_all(&install)?;
            let dir = if iso.exists("install.a64/vmlinuz") && vm.arch == Arch::Aarch64 { "install.a64" } else { "install.amd" };
            iso.extract(&format!("{dir}/vmlinuz"), &install.join("vmlinuz"))?;
            iso.extract(&format!("{dir}/initrd.gz"), &install.join("initrd"))?;
            // preseed.cfg in de initrd: Debian leest die automatisch, nog vóór de taalkeuze.
            let mut f = std::fs::OpenOptions::new().append(true).open(install.join("initrd"))?;
            let len = f.metadata()?.len();
            f.write_all(&vec![0u8; ((4 - len % 4) % 4) as usize])?;
            f.write_all(&cpio_with("preseed.cfg", debian_preseed(setup).as_bytes()))?;
            std::fs::write(install.join("append"), "auto=true priority=critical quiet ---")?;
        }
    }
    Ok(kind)
}

/// Bestanden voor de start (als er een automatische installatie klaarstaat).
pub fn prepared(vm_dir: &Path) -> Option<Prepared> {
    let media = vm_dir.join("unattend");
    if !media.is_dir() {
        return None;
    }
    let install = vm_dir.join("install");
    let kernel = std::fs::read_to_string(install.join("append")).ok().map(|append| DirectKernel {
        kernel: install.join("vmlinuz"),
        initrd: install.join("initrd"),
        append: append.trim().to_string(),
    });
    Some(Prepared { media_dir: media, kernel })
}

/// Wis alles van de automatische installatie (bevat wachtwoordgegevens).
pub fn cleanup(vm_dir: &Path) {
    let _ = std::fs::remove_dir_all(vm_dir.join("unattend"));
    let _ = std::fs::remove_dir_all(vm_dir.join("install"));
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn setup() -> UnattendedSetup {
        UnattendedSetup {
            username: "yorben".into(),
            password: "Geheim & <veilig>".into(),
            full_name: "Yorben G".into(),
            hostname: "yorvm-test".into(),
            region: "nl-BE".into(),
            product_key: String::new(),
            desktop: false,
        }
    }

    #[test]
    fn validation() {
        setup().validate().unwrap();
        let mut s = setup();
        s.username = "Root".into();
        assert!(s.validate().is_err());
        s.username = "root".into();
        assert!(s.validate().is_err());
        let mut s = setup();
        s.hostname = "veel-te-lange-computernaam".into();
        assert!(s.validate().is_err());
        let mut s = setup();
        s.product_key = "ABC".into();
        assert!(s.validate().is_err());
        s.product_key = "AAAAA-BBBBB-CCCCC-DDDDD-EEEEE".into();
        s.validate().unwrap();
    }

    #[test]
    fn manual_windows_xml_installs_drivers_and_bypass_only_when_needed() {
        for bypass in [false, true] {
            let x = manual_windows_xml(bypass);
            let doc = roxmltree::Document::parse(&x).expect("geldige XML");
            // Altijd: drivers en gedeelde mappen na de eerste aanmelding, voor x64 en ARM64.
            let cmds = doc.descendants().filter(|n| n.has_tag_name("CommandLine")).count();
            assert_eq!(cmds, 8, "4 opdrachten voor elke architectuur");
            assert!(x.contains("YORVMTOOLS") && x.contains("-Setup") && x.contains("WebClient"));
            assert!(x.contains("pass=\"oobeSystem\""));
            // Nooit accounts of andere overname van de installatie.
            assert!(!x.contains("UserAccounts") && !x.contains("AutoLogon") && !x.contains("<OOBE>"));
            assert_eq!(x.contains("BypassTPMCheck"), bypass);
            assert_eq!(x.contains("pass=\"windowsPE\""), bypass);
        }
    }

    #[test]
    fn windows_xml_is_valid_and_complete() {
        let vm = crate::templates::find("windows11").unwrap().instantiate("W");
        let x = windows_xml(&setup(), &vm, "nl-NL");
        let doc = roxmltree::Document::parse(&x).expect("geldige XML");
        let text = |tag: &str| doc.descendants().filter(|n| n.has_tag_name(tag)).filter_map(|n| n.text()).collect::<Vec<_>>();
        assert_eq!(text("Name"), vec!["yorben"]);
        assert_eq!(text("ComputerName"), vec!["yorvm-test"]);
        assert!(text("Key").contains(&WINDOWS_PRO_SETUP_KEY));
        assert!(text("PartitionID").contains(&"3")); // UEFI-indeling
        assert!(x.contains("processorArchitecture=\"amd64\"") && !x.contains("arm64"));
        assert!(x.contains("BypassTPMCheck") && x.contains("BypassNRO") && x.contains("WebClient"));
        assert!(x.contains("YORVMTOOLS") && x.contains("-Setup"));
        assert!(!x.contains("Geheim"), "wachtwoord niet in platte tekst");
        // Wachtwoordcodering zoals Windows die verwacht.
        assert_eq!(win_password("a"), base64(&"aPassword".encode_utf16().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>()));
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        let arm = crate::templates::find("windows11-arm").unwrap().instantiate("A");
        assert!(windows_xml(&setup(), &arm, "en-US").contains("processorArchitecture=\"arm64\""));
        let mut bios = vm.clone();
        bios.uefi = false;
        bios.secure_boot = false;
        assert!(windows_xml(&setup(), &bios, "en-US").contains("<Active>true</Active>"));
    }

    #[test]
    fn linux_files() {
        let u = ubuntu_user_data(&setup());
        assert!(u.starts_with("#cloud-config") && u.contains("autoinstall:") && u.contains("layout: be"));
        let hash = u.lines().find(|l| l.contains("password:")).unwrap();
        assert!(hash.contains("'$6$") && !u.contains("Geheim"));
        assert!(u.contains("yorvm-shares.service") && u.contains("encoding: b64"));
        let p = debian_preseed(&setup());
        assert!(p.contains("preseed/late_command") && p.contains("systemctl enable yorvm-shares.service"));
        // Toetsenbord ook in het geinstalleerde systeem (F39), niet alleen tijdens de installatie.
        assert!(p.contains("keyboard-configuration/layoutcode string be") && p.contains("XKBLAYOUT=be") && p.contains("> /etc/default/keyboard'"));
        assert!(p.contains("partman/early_command string DISK=$(for d in $(list-devices disk)") && p.contains("debconf-set grub-installer/bootdev"));
        // Het commando moet geldige shell zijn (het draait in de busybox van het installatieprogramma).
        #[cfg(unix)]
        assert!(std::process::Command::new("sh").args(["-n", "-c", DEBIAN_DISK_CMD]).status().unwrap().success());
        assert!(p.contains("d-i passwd/username string yorben") && p.contains("user-password-crypted password $6$"));
        // cpio: correcte magic, uitlijning en afsluiter
        let c = cpio_with("preseed.cfg", b"abc");
        assert!(c.starts_with(b"070701") && c.len().is_multiple_of(4));
        assert!(c.windows(10).any(|w| w == b"TRAILER!!!"));
    }

    #[test]
    fn crypt_matches_system_crypt() {
        // Controle met de crypt() van de C-bibliotheek (via perl), zoals Linux zelf inlogt.
        let h = crypt_password("test123");
        assert!(h.starts_with("$6$"));
        let salt_part = &h[..h.rfind('$').unwrap() + 1];
        let Ok(out) = std::process::Command::new("perl")
            .args(["-e", "print crypt($ARGV[0], $ARGV[1])", "test123", salt_part])
            .output()
        else {
            return;
        };
        if out.status.success() && !out.stdout.is_empty() {
            assert_eq!(String::from_utf8_lossy(&out.stdout), h);
        }
    }

    /// Bouw een kleine ISO met xorriso/genisoimage (als aanwezig) en test lezen + herkennen.
    #[test]
    fn iso_reader_and_detection() {
        let tool = ["xorriso", "genisoimage", "mkisofs"].into_iter().find(|t| std::process::Command::new(t).arg("-version").output().is_ok());
        let Some(tool) = tool else { eprintln!("geen ISO-maker, test overgeslagen"); return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(src.join("casper")).unwrap();
        std::fs::write(src.join("casper/vmlinuz"), vec![7u8; 5000]).unwrap();
        std::fs::write(src.join("casper/initrd"), b"INITRD").unwrap();
        let iso = d.path().join("u.iso");
        let mut cmd = std::process::Command::new(tool);
        if tool == "xorriso" {
            cmd.args(["-as", "mkisofs"]);
        }
        let ok = cmd.args(["-J", "-r", "-quiet", "-o"]).arg(&iso).arg(&src).status().unwrap().success();
        assert!(ok);
        assert_eq!(detect(&iso).unwrap(), Some(Installer::Ubuntu));
        let mut i = Iso::open(&iso).unwrap();
        let out = d.path().join("k");
        i.extract("CASPER/VMLINUZ", &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), vec![7u8; 5000]);
        assert!(!i.exists("sources/install.wim"));

        let mut vm = crate::templates::find("linux-x86").unwrap().instantiate("U");
        vm.iso = Some(iso.clone());
        let vmdir = d.path().join("vm");
        std::fs::create_dir_all(&vmdir).unwrap();
        assert_eq!(prepare(&vm, &vmdir, &setup()).unwrap(), Installer::Ubuntu);
        let p = prepared(&vmdir).unwrap();
        assert!(p.media_dir.join("user-data").is_file() && p.media_dir.join("meta-data").is_file());
        let k = p.kernel.unwrap();
        assert_eq!(std::fs::read(&k.initrd).unwrap(), b"INITRD");
        assert!(k.append.starts_with("autoinstall"));
        cleanup(&vmdir);
        assert!(prepared(&vmdir).is_none());
    }
}
