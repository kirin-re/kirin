static const char *const messages[] = {"boot ok", "sensor fault", "low battery", 0};
static unsigned int counter;
static unsigned short ports[4] = {0x3f8, 0x2f8, 0x3e8, 0x2e8};
volatile unsigned char *const uart = (unsigned char *)0x10000000;
static const unsigned int crc_table[8] = {0, 0x77073096, 0xee0e612c, 0x990951ba, 0x076dc419, 0x706af48f, 0xe963a535, 0x9e6495a3};
void puts_(const char *s) { while (*s) *uart = *s++; }
unsigned int crc(unsigned char b) { return crc_table[b & 7] ^ counter; }
__attribute__((noinline)) void report(int i) { puts_(messages[i]); puts_("\r\n"); counter += ports[i & 3]; }
void _start(void) { puts_("firmware v1.2"); for (int i = 0; messages[i]; i++) report(i); counter = crc(counter); for(;;); }
