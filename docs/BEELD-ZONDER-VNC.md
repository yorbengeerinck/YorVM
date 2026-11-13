# Beeld zonder VNC (golf 3, taak 3): onderzoek en plan

Stand: 13 november 2026. Aanleiding: de metingen in VLOEIEND-BEELD.md. JavaScript
is niet de rem (JS onder 10%), compressie ook niet. QEMU levert via VNC niet meer
dan ongeveer 10 tot 16 MB/s. Met Scherp halen we zo ongeveer 25 fps op video.

## 1. Wat de meegeleverde QEMU (11.1.3, Windows x64) kan

Nagekeken in het programma zelf (`-display help`, `-device help` en de teksten in
`qemu-system-x86_64.exe`):

| Onderdeel | Aanwezig | Betekenis |
|---|---|---|
| `-display dbus` met `p2p=yes` | ja | beeld en invoer via een privé D-Bus-verbinding |
| `org.qemu.Display1.Listener.Win32.Map` / `ScanoutMap` / `UpdateMap` | ja | **framebuffer als gedeeld geheugen op Windows** |
| QMP `get-win32-socket` | ja | de app krijgt een eigen socket, zonder poort |
| `Listener.Win32.D3d11` / `ScanoutTexture2d` | ja, in de code | beeld als GPU-textuur; vraagt een build met ANGLE (EGL), en die DLL's ontbreken |
| `virtio-vga-gl`, `virtio-gpu-gl`, `libvirglrenderer-1.dll` | ja | 3D voor Linux-gasten; vraagt een OpenGL-weergave |
| `egl-headless` | ja | vraagt EGL, die op deze Windows-build ontbreekt |
| SPICE (`libspice-server-1.dll`, `qxl`) | ja | ook een netwerkprotocol: zelfde soort route als VNC |

Conclusie: de **2D-route via gedeeld geheugen werkt met de QEMU die we al meeleveren.**
Er is geen nieuwe QEMU-build nodig. SPICE valt af: dat is net als VNC een protocol
voor bureaublad op afstand, met coderen en versturen.

## 2. Hoe de nieuwe route werkt

```
Gast tekent in framebuffer
  -> QEMU (display dbus, p2p) meldt ScanoutMap(handle, breedte, hoogte, stride) één keer
  -> per wijziging UpdateMap(x, y, b, h): alleen "dit rechthoekje is veranderd"
  -> YorVM (Rust) leest de pixels rechtstreeks uit hetzelfde geheugen (MapViewOfFile)
  -> doorgeven aan het venster (zie 3)
```

Er wordt niets gecodeerd of gecomprimeerd, en er gaat niets over TCP. Per beeld
gaat er alleen een kort bericht met een rechthoek. Dit is hetzelfde principe als bij
VMware: de host leest het geheugen van de gast rechtstreeks.

VNC kan in de eerste fase gewoon blijven draaien naast D-Bus (QEMU staat `-vnc`
naast `-display dbus` toe), voor toetsenbord, muis, klembord en resolutie. Zo
verandert er per stap maar één ding.

## 3. Het lastigste stuk: van Rust naar het venster

De app is een WebView2-venster (Tauri). Er zijn twee manieren om de pixels daarin te krijgen:

**A. WebView2 SharedBuffer (aanbevolen eerst).** Rust maakt met
`CreateSharedBuffer` een gedeeld geheugenblok dat JavaScript als ArrayBuffer ziet,
zonder kopie door het berichtenkanaal. Per wijziging kopieert Rust de veranderde
rechthoek uit het geheugen van QEMU naar dat blok. Een vol beeld van 1272x715 is
3,6 MB, en het kopiëren daarvan kost minder dan een milliseconde. JS krijgt een kort
bericht en zet de rechthoek met WebGL (`texSubImage2D`) op het scherm.
Voordeel: de rest van de interface blijft HTML. Nadeel: alleen voor Windows (op
Linux en macOS is iets anders nodig), en het gaat via `with_webview` en
`webview2-com`, buiten de gewone Tauri-API om.

**B. Eigen venster bovenop de WebView.** Rust tekent met Direct3D in een eigen
venster op de plek van het schermvak. Dit is het snelst en lijkt het meest op
VMware, maar meldingen en dialogen van de HTML-interface vallen dan achter het
beeld, en positie en grootte moeten altijd gelijk lopen. Pas doen als A niet volstaat.

## 4. Stappenplan

Elke stap eindigt met een meting. We gaan pas verder als de meting goed is.

**Stap 0: proefmeting (klein, beslist alles).** Een losse Rust-testtool die QEMU start
met `-display dbus,p2p=yes` naast de bestaande VNC. Via QMP `get-win32-socket` en
`add_client` verbindt ze, ontvangt `ScanoutMap` en telt `UpdateMap` per seconde
tijdens dezelfde video.
- Haalt QEMU zo 50 tot 60 updates per seconde: dan zat de rem in de VNC-route en
  loont de verbouwing.
- Blijft het rond 25: dan zit de rem dieper (het bijhouden van gewijzigde stukken
  bij WHPX, of de hoofdlus van QEMU), en helpt een andere route niet. Dan stoppen we
  hier en hebben we niets kapotgemaakt.
- Bouwsteen: de Rust-crate `qemu-display` (van de maker van de D-Bus-weergave), die
  `ScanoutMap` op Windows al afhandelt. Of die op Windows goed bouwt en werkt, is
  nog niet nagekeken; dat is deel van stap 0.

**Stap 1: beeld via SharedBuffer in de app (middelgroot).** Achter een schakelaar in
Voorkeuren ("Beeldroute: VNC / Direct (test)"). Invoer, klembord en resolutie blijven
via VNC. De meetregel krijgt dezelfde velden (fps, reactie), zodat we VNC en Direct
op dezelfde video kunnen vergelijken.

**Stap 2: invoer en resolutie via D-Bus (middelgroot).** D-Bus heeft eigen
interfaces voor Keyboard, Mouse en het doorgeven van de venstergrootte (`SetUIInfo`)
en Clipboard. Daarna is VNC alleen nog een terugvaloptie. Pas als stap 1 bewezen is.

**Stap 3: Linux en macOS.** Hetzelfde ontwerp met `Listener.Unix.Map` (gedeeld
geheugen via een fd). Alleen de weg naar het venster verschilt per OS.

## 5. Beveiliging (waarom dit ook veiliger is)

- **Geen poort meer.** VNC luistert nu op 127.0.0.1 met een wachtwoord. Elk proces op
  de pc kan proberen te verbinden. De D-Bus-socket gaat via QMP rechtstreeks naar
  YorVM; er is niets om op te verbinden.
- **QEMU controleert de ontvanger.** Voor de gedeelde mapping vraagt QEMU de PID van
  de andere kant op en dupliceert het handle alleen naar dat proces.
- **Alleen pixels.** De gast levert nog steeds alleen een framebuffer af, net als bij
  VNC. Er komt geen nieuwe gastcode in de host, wat bij 3D wel zo is (zie 6).
- Aandachtspunt: de mapping alleen-lezen openen in YorVM, en afmetingen en stride
  uit `ScanoutMap` controleren tegen de grootte van de mapping, voordat we lezen.
  Dat is invoer van buitenaf (QEMU, en daarachter de gast).

## 6. En 3D, het tekenen door de GPU in plaats van de processor?

Eerlijk antwoord: voor een **Windows-gast op een Windows-host** bestaat er nu geen
bruikbare route.

- **Gastdrivers zijn experimenteel en alleen voor Linux-hosts.** Er zijn
  community-drivers voor 3D in Windows-gasten via virtio-gpu (Yttrium viogpu3d,
  vgpu3d, vmlab-win3d). Ze zijn allemaal test-ondertekend: testmodus is nodig en
  Secure Boot moet uit. Ze steunen op Venus/virglrenderer met Vulkan en dma-buf op
  een **Linux**-host. Bij Yttrium is een crashlus van DWM gemeld op Windows 11 24H2.
- **Op een Windows-host** ontbreken hier EGL/ANGLE, en Venus vraagt dma-buf, dat
  Windows niet heeft.
- **Hyper-V GPU-P** (GPU-partitionering, zoals Easy-GPU-PV) geeft echte DirectX in
  een Windows-gast. Maar het werkt alleen met Hyper-V-VM's, niet met QEMU/WHPX, en
  Hyper-V zit niet in Windows 11 Home.

Wat wel klopt: bij jouw meting tekende de gast 64 fps met de processor (TestUFO in de
VM). Het tekenen is nu dus niet de rem, het vervoer naar het venster wel. Daarom
eerst taak 3. 3D blijft op de kaart voor golf 4:
- Linux-gasten: virgl via `virtio-vga-gl`; eerst testen in "apart venster" met
  `-display gtk,gl=on`.
- Windows-gasten op een Linux-host: een van de drivers hierboven, zodra er een
  ondertekende versie is.
- Een aparte Hyper-V-route voor Windows Pro: GPU-P.

## Bronnen
- QEMU D-Bus display: https://qemu.readthedocs.io/en/master/interop/dbus-display.html
- Gedeeld geheugen op win32: https://qemu.googlesource.com/qemu/+/48dddba1763b2134e81ae6765b19184fd907f142
- WebView2 SharedBuffer: https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2.postsharedbuffertoscript
- vgpu3d: https://github.com/fastchain/vgpu3d
- Yttrium viogpu3d: https://github.com/milesbuckton/yttrium-virtio-gpu
- Crashlus DWM: https://github.com/arehnman/yttrium-virtio-gpu/issues/21
- vmlab-win3d: https://github.com/VMLabDev/vmlab-win3d
