#ifndef GLOBALS_H
#define GLOBALS_H

// Parallel port device (ppdev). Works under kernel lockdown (Secure Boot) and
// without root: the device is group "lp", so run pportd as a member of lp.
#ifndef PPDEV
#define PPDEV "/dev/parport0"
#endif

#define CFG_VERSION 2

#define PARA_LOOP(i) for (int i = 0; i < 8; i++)

#define FIRST_DAY(range) ((range >> 24) & 0xFF)
#define FIRST_MONTH(range) ((range >> 16) & 0xFF)
#define LAST_DAY(range) ((range >> 8) & 0xFF)
#define LAST_MONTH(range) (range & 0xFF)

static const char *const months[] = {"JANVIER",   "FÉVRIER", "MARS",     "AVRIL",
                         "MAI",       "JUIN",    "JUILLET",  "AOÛT",
                         "SEPTEMBRE", "OCTOBRE", "NOVEMBRE", "DÉCEMBRE"};

#endif // GLOBALS_H