# Afspraken voor YorVM

Deze afspraken gelden voor elke wijziging, door wie ook.

1. **Pariteit:** elke functie werkt op Windows, macOS en Linux, op x86_64 én
   ARM64. Zie [docs/PARITEIT.md](docs/PARITEIT.md) en werk die tabel bij in
   dezelfde commit.
2. **Niets apart installeren:** alles wat een gebruiker anders zelf moet
   installeren of instellen, regelt de installer of de app (met hooguit één
   toestemmingsvenster van het OS). Zie `core/src/hostsetup.rs`.
3. **Testen met echte QEMU** waar dat kan (`cargo test -p yorvm-core`).
4. **Taal:** Nederlands in de app en de documentatie, zonder lange streepjes
   (de Engelse em- en en-dash).
5. **Commits** op naam van Yorben Geerinck, zonder co-auteurs.
