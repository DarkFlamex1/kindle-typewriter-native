// Stands in for the Kindle's libace_bt.so, with a few devices around. What a
// device does when it is paired depends on the last byte of its address.
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct { uint8_t b[6]; } Address;
typedef struct { int type; size_t len; void *val; } Property;
typedef struct { size_t size; void *adapter; void (*bond)(int, Address *, uint8_t); void *acl; } Common;
typedef struct {
    size_t size;
    void (*discovery)(int);
    void *mode, *connection;
    void (*found)(Address *, int, Property *);
    void (*profile)(int, Address *, int, int);
    void *audio;
} Classic;
typedef struct { size_t size; Common common; Classic classic; } Callbacks;
typedef struct {
    size_t size;
    void (*pin)(Address *, uint8_t *, int, bool);
    void (*ssp)(Address *, uint8_t *, int, int, uint32_t);
} Security;

static Callbacks cb;
static Security sec;
static bool scanning, bonded_old = true;

static void note(const char *what, int value) {
    FILE *f = fopen("bluetooth-calls", "a");
    fprintf(f, "%s %d\n", what, value);
    fclose(f);
}

static void run(void *(*f)(void *), void *arg) {
    pthread_t t;
    pthread_create(&t, NULL, f, arg);
    pthread_detach(t);
}

static void found(int last, uint32_t class, uint8_t type, const char *name) {
    Address a = {{0xAA, 0xBB, 0xCC, 0, 0, last}};
    char text[249] = "";
    strcpy(text, name);
    Property p[] = {{1, sizeof text, text}, {4, 4, &class}, {5, 1, &type}, {0xFF, 0, NULL}};
    cb.classic.found(&a, 4, p);
}

static void *scan(void *_) {
    cb.classic.discovery(1);
    usleep(300000);
    found(1, 0x2540, 1, "Real Keys");
    found(9, 0x5a020c, 1, "Somebody's phone");
    found(2, 0, 2, "Low Energy Keys");
    found(3, 0x540, 1, "Broken Keys");
    found(4, 0x540, 1, "Old Keys");
    found(5, 0x540, 1, "Known Keys");
    found(1, 0x2540, 1, "Real Keys");
    usleep(500000);
    if (scanning) cb.classic.discovery(0);
    scanning = false;
    return _;
}

static void bond(Address *a, int state, int status) { cb.common.bond(status, a, state); }

static void *finish(void *arg) {
    Address *a = arg;
    usleep(100000);
    bond(a, 2, 0);
    usleep(300000);
    cb.classic.profile(0, a, 5, 2);
    cb.classic.profile(0, a, 5, 0);
    free(a);
    return NULL;
}

static Address *copy(Address *a) { return memcpy(malloc(6), a, 6); }

static void *pairing(void *arg) {
    Address *a = arg;
    uint8_t name[249] = "x";
    bond(a, 1, 0);
    usleep(100000);
    switch (a->b[5]) {
    case 1: sec.ssp(a, name, 0x2540, 1, 42817); break;
    case 2: sec.ssp(a, name, 0, 4, 123456); break;
    case 3: bond(a, 0, -206); break;
    case 4: sec.pin(a, name, 0x540, false); break;
    default: sec.ssp(a, name, 0x540, 3, 0);
    }
    if (a->b[5] == 2) return finish(a);
    free(a);
    return NULL;
}

int aceBT_openSession(int type, void *none, void **session) {
    (void)none;
    note("open", type);
    *session = &cb;
    return getenv("FAKE_NO_SERVICE") ? -1 : 0;
}
int aceBT_closeSession(void *s) { (void)s; note("close", 0); return 0; }
int aceBT_registerClientCallbacks(void *s, Callbacks *c) { (void)s; cb = *c; return c->size == sizeof cb ? 0 : -5; }
int aceBT_registerAsSecurityClient(void *s, Security *c) { (void)s; sec = *c; return 0; }
int aceBT_startDeviceDiscovery(void *s) { (void)s; note("scan", 1); scanning = true; run(scan, NULL); return 0; }
int aceBT_stopDeviceDiscovery(void *s) {
    (void)s;
    note("scan", 0);
    if (scanning) cb.classic.discovery(0);
    scanning = false;
    return 0;
}
int aceBT_getBondState(Address *a, uint8_t *state) { *state = a->b[5] == 5 && bonded_old ? 2 : 0; return 0; }
int aceBT_pair(Address *a, uint8_t transport) { note("pair", a->b[5] * 10 + transport); run(pairing, copy(a)); return 0; }
int aceBT_unpair(Address *a) { note("unpair", a->b[5]); bonded_old = false; bond(a, 0, 0); return 0; }
int aceBT_cancelPair(Address *a) { note("cancel", a->b[5]); return 0; }
int aceBT_setPairingPin(Address *a, bool yes, uint8_t length, uint8_t *pin) {
    note("pin", yes && length == 4 && pin[0] >= '0' && pin[3] <= '9');
    run(finish, copy(a));
    return 0;
}
int aceBT_setSSPReply(Address *a, bool yes, int variant, uint32_t code) {
    note("ssp", yes * 1000000 + variant * 100000 + code % 100000);
    if (yes) run(finish, copy(a));
    return 0;
}
