# Security

Please report a security problem privately, with the **Report a vulnerability** button on this
repository's **Security** tab, rather than in a public issue.

Pear reads files it cannot trust: cartridge images (`.nds`), zip archives, battery saves
(`.sav`), save states, the firmware settings file it keeps between sessions (`firmware.bin`) and
input scripts. A crash, hang or memory error that a crafted file can cause is worth reporting.
