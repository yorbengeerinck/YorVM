# Testlijst golf 3 (importeren, wat alleen met echte VM's te bewijzen is)

Per bron één echte VM importeren. Noteer de datum en wat het rapport zei,
wat de teststart zei, en of de VM daarna echt opstart. Een groen vinkje in de
matrix betekent: op die combinatie echt getest.

## Hoe

1. Kies "VM importeren" en open het bronbestand. Lees het rapport.
2. Importeer. Zeg ja op de teststart. Noteer het oordeel en eventuele recepten.
3. Start de VM zelf. Komt hij tot het inlogscherm? Werkt het netwerk?
4. Zet pas daarna de schijf en netwerkkaart op virtio (Instellingen) als de
   drivers erin staan, en start opnieuw.

## Matrix

| Bron | Gast | Rapport klopt | Teststart | Start echt | Datum |
|---|---|---|---|---|---|
| VirtualBox (.vbox, SATA) | Windows 10 | | | | |
| VirtualBox (.vbox, IDE, oud) | Windows 7 of XP | | | | |
| VirtualBox met snapshot | Windows 10 | | | | |
| VMware (.vmx, LSI Logic) | Windows 10 | | | | |
| VMware (.vmx, NVMe, UEFI) | Windows 11 met vTPM | | | | |
| OVA van VirtualBox | Ubuntu | | | | |
| Los .vmdk of .vhdx | Linux | | | | |
| Hyper-V (.vhdx) | Windows 11 | | | | |

## Te letten op

- Windows met BitLocker en TPM vraagt om de herstelsleutel: dat staat vooraf in
  het rapport.
- Een schijf met een verkeerde extensie of een verwijzing buiten de map moet
  geweigerd worden met een duidelijke reden.
- De teststart mag de geïmporteerde VM niet veranderen: start hem daarna en
  controleer dat er niets raars in zit.
