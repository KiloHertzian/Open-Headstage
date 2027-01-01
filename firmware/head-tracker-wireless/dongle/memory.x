/* Seeed XIAO nRF52840 with its Adafruit UF2 bootloader and SoftDevice S140
   7.3.0. The application starts at 0x27000, behind the SoftDevice. The
   bootloader writes nothing from 0xEA000 on. The first 8 bytes of RAM belong
   to the master boot record. */
MEMORY {
    FLASH : ORIGIN = 0x27000, LENGTH = 0xEA000 - 0x27000
    RAM   : ORIGIN = 0x20000008, LENGTH = 256K - 8
}
