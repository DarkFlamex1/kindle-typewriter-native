// Finds and pairs Bluetooth keyboards for the typewriter, through the Kindle's
// own libace_bt.so. The Kindle's lists only show audio devices.
//
// Prints one line per event:
//   ready | scanning | scanned
//   device ADDRESS CLASS TYPE PAIRED NAME     CLASS in hex, TYPE 2 is Low Energy
//   confirm CODE    does the keyboard show this code? answer yes or no
//   type CODE       to be typed on the keyboard
//   paired ADDRESS | connected ADDRESS | failed REASON | error REASON
// Reads: scan | pair ADDRESS TYPE | again ADDRESS TYPE | yes | no | cancel
// It ends when its input is closed. `again` forgets the old pairing first.
//
// The library calls back from its own threads. Those only put the event in a
// pipe, and everything else happens in main.
//
// There is no Kindle toolchain here, so libc is declared by hand and build.sh
// links against empty stand-ins for the Kindle's libraries.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct pollfd { int fd; short events, revents; };
struct passwd { char *name, *password; unsigned uid, gid; };
int snprintf(char *, size_t, const char *, ...);
int sscanf(const char *, const char *, ...);
long write(int, const void *, size_t);
long read(int, void *, size_t);
int open(const char *, int, ...);
int close(int);
int pipe(int *);
int poll(struct pollfd *, unsigned long, int);
void *dlopen(const char *, int);
void *dlsym(void *, const char *);
char *dlerror(void);
void *memcpy(void *, const void *, size_t);
void *memset(void *, int, size_t);
void *memmove(void *, const void *, size_t);
void *memchr(const void *, int, size_t);
int memcmp(const void *, const void *, size_t);
int strcmp(const char *, const char *);
size_t strlen(const char *);
unsigned alarm(unsigned);
long time(long *);
int system(const char *);
unsigned getuid(void);
int setuid(unsigned);
int setgid(unsigned);
int initgroups(const char *, unsigned);
struct passwd *getpwnam(const char *);
int execv(const char *, char *const *);
void *signal(int, void *);
_Noreturn void _exit(int);

// The parts of libace_bt.so that are used here
typedef struct { uint8_t b[6]; } Address;
typedef struct { int type; size_t len; void *val; } Property;
enum { NAME = 1, CLASS = 4, TYPE = 5, FRIENDLY_NAME = 10 };
enum { CONFIRM = 1, ENTER = 2, CONSENT = 3, SHOW = 4 };
enum { BOND_NONE, BONDING, BONDED };
enum { INPUT_DEVICE = 5, CONNECTED = 0 };

typedef struct {
    size_t size;
    void (*adapter_state)(int);
    void (*bond_state)(int, Address *, uint8_t);
    void (*acl_state)(void);
} CommonCallbacks;
typedef struct {
    size_t size;
    void (*discovery_state)(int);
    void (*scan_mode)(int);
    void (*connection_state)(int, Address *, int);
    void (*discovered)(Address *, int, Property *);
    void (*profile_state)(int, Address *, int, int);
    void (*audio_state)(Address *, int, int);
} ClassicCallbacks;
typedef struct { size_t size; CommonCallbacks common; ClassicCallbacks classic; } Callbacks;
typedef struct {
    size_t size;
    void (*pin)(Address *, uint8_t *, int, int); // the last is a bool
    void (*ssp)(Address *, uint8_t *, int, int, uint32_t);
} SecurityCallbacks;

static int (*open_session)(int, void *, void **);
static int (*close_session)(void *);
static int (*register_callbacks)(void *, Callbacks *);
static int (*register_security)(void *, SecurityCallbacks *);
static int (*start_discovery)(void *);
static int (*stop_discovery)(void *);
static int (*bond_state)(Address *, uint8_t *);
static int (*pair)(Address *, uint8_t);
static int (*unpair)(Address *);
static int (*cancel_pair)(Address *);
static int (*set_pin)(Address *, bool, uint8_t, uint8_t *);
static int (*ssp_reply)(Address *, bool, int, uint32_t);

typedef struct {
    enum { SCAN_STATE, DEVICE, BOND, SSP, PIN, PROFILE } kind;
    int status, state, variant;
    uint32_t value;
    Address address;
    uint8_t type;
    char name[250];
} Event;

static int events[2];
static void *session;

#define SAY(...) say(1, line, snprintf(line, sizeof line, __VA_ARGS__), sizeof line)
#define LOG(...) say(2, line, snprintf(line, sizeof line, __VA_ARGS__), sizeof line)
static char line[400];

static void say(int fd, char *text, int length, int most) {
    if (length >= most - 1) length = most - 2;
    text[length] = '\n';
    // This fails when the app has just gone. Main sees that at its input, and
    // must still stop the search.
    (void)!write(fd, text, length + 1);
}

static void send(const Event *e) { (void)!write(events[1], e, sizeof *e); }

static void on_discovery(int state) { send(&(Event){.kind = SCAN_STATE, .state = state}); }
static void on_bond(int status, Address *a, uint8_t state) {
    send(&(Event){.kind = BOND, .status = status, .state = state, .address = *a});
}
static void on_profile(int status, Address *a, int profile, int state) {
    send(&(Event){.kind = PROFILE, .status = status, .variant = profile, .state = state, .address = *a});
}
static void on_ssp(Address *a, uint8_t *name, int class, int variant, uint32_t code) {
    (void)name;
    send(&(Event){.kind = SSP, .variant = variant, .value = code, .state = class, .address = *a});
}
static void on_pin(Address *a, uint8_t *name, int class, int long_pin) {
    (void)name;
    send(&(Event){.kind = PIN, .state = class, .variant = long_pin, .address = *a});
}
static void on_device(Address *a, int count, Property *p) {
    Event e = {.kind = DEVICE, .address = *a};
    for (int i = 0; i < count; i++) {
        if (!p[i].val) continue;
        if (p[i].type == CLASS && p[i].len >= 4) memcpy(&e.value, p[i].val, 4);
        if (p[i].type == TYPE && p[i].len >= 1) memcpy(&e.type, p[i].val, 1);
        if (p[i].type == NAME || (p[i].type == FRIENDLY_NAME && !e.name[0])) {
            size_t most = p[i].len < sizeof e.name - 1 ? p[i].len : sizeof e.name - 1;
            const char *from = p[i].val;
            size_t n = 0;
            for (; n < most && from[n]; n++) e.name[n] = (uint8_t)from[n] < ' ' ? ' ' : from[n];
            e.name[n] = 0;
        }
    }
    send(&e);
}
static void ignore(void) {}

static bool load(void) {
    void *lib = dlopen("libace_bt.so", 2 /* RTLD_NOW */);
    if (!lib) {
        LOG("%s", dlerror());
        SAY("error This Kindle has no Bluetooth library");
        return false;
    }
    const struct { const char *name; void *to; } functions[] = {
        {"aceBT_openSession", &open_session},
        {"aceBT_closeSession", &close_session},
        {"aceBT_registerClientCallbacks", &register_callbacks},
        {"aceBT_registerAsSecurityClient", &register_security},
        {"aceBT_startDeviceDiscovery", &start_discovery},
        {"aceBT_stopDeviceDiscovery", &stop_discovery},
        {"aceBT_getBondState", &bond_state},
        {"aceBT_pair", &pair},
        {"aceBT_unpair", &unpair},
        {"aceBT_cancelPair", &cancel_pair},
        {"aceBT_setPairingPin", &set_pin},
        {"aceBT_setSSPReply", &ssp_reply},
    };
    for (size_t i = 0; i < sizeof functions / sizeof *functions; i++) {
        void *f = dlsym(lib, functions[i].name);
        if (!f) {
            SAY("error This firmware lacks %s", functions[i].name);
            return false;
        }
        memcpy(functions[i].to, &f, sizeof f);
    }
    return true;
}

static bool connect(char **argv) {
    // 1 is classic and Low Energy, 2 is classic only.
    for (int type = 1; type <= 2; type++) {
        int status = open_session(type, NULL, &session);
        LOG("session type %d: status %d", type, status);
        if (!status && session) return true;
    }
    // The service may only serve its own user. Try once more as that one.
    struct passwd *user = getuid() ? NULL : getpwnam("bluetooth");
    if (user && !initgroups("bluetooth", user->gid) && !setgid(user->gid) && !setuid(user->uid)) {
        LOG("trying again as the bluetooth user");
        execv("/proc/self/exe", argv);
        LOG("that did not start");
    }
    SAY("error The Bluetooth service did not answer");
    return false;
}

static bool parse_address(const char *text, Address *a) {
    unsigned b[6];
    if (sscanf(text, "%2x:%2x:%2x:%2x:%2x:%2x", b, b + 1, b + 2, b + 3, b + 4, b + 5) != 6) return false;
    for (int i = 0; i < 6; i++) a->b[i] = b[i];
    return true;
}

static const char *show(const Address *a) {
    static char text[18];
    const uint8_t *b = a->b;
    snprintf(text, sizeof text, "%02X:%02X:%02X:%02X:%02X:%02X", b[0], b[1], b[2], b[3], b[4], b[5]);
    return text;
}

// The pairing in progress
static struct {
    enum { NOTHING, FORGETTING, PAIRING, WAITING } step;
    Address address;
    uint8_t transport;
    long since;
    int asked;       // the kind of question that waits for yes or no
    uint32_t code;
    bool nudged;
} job;

static bool scanning, want_scan;
static long scan_after;

static void scan(void) {
    if (scanning || job.step) return;
    int status = start_discovery(session);
    LOG("start discovery: status %d", status);
    want_scan = status != 0;
    // It is busy while the Kindle looks for devices it knows.
    scan_after = time(NULL) + 2;
}

static void give_up(const char *why) {
    if (job.step == PAIRING) cancel_pair(&job.address);
    job.step = NOTHING;
    SAY("failed %s", why);
}

static void start_pairing(void) {
    int status = pair(&job.address, job.transport);
    LOG("pair %s transport %d: status %d", show(&job.address), job.transport, status);
    job.step = PAIRING;
    job.since = time(NULL);
    if (status) give_up("The Kindle could not start pairing");
}

static void command(char *text) {
    char address[20] = "";
    unsigned type = 0;
    LOG("> %s", text);
    bool again = sscanf(text, "again %19s %u", address, &type) >= 1;
    if (again || sscanf(text, "pair %19s %u", address, &type) >= 1) {
        if (job.step) return;
        memset(&job, 0, sizeof job);
        if (!parse_address(address, &job.address)) return give_up("Bad address");
        // Looking for devices and pairing at once makes both unreliable.
        if (scanning) stop_discovery(session);
        want_scan = false;
        job.transport = type == 1 || type == 2 ? type : 0;
        job.since = time(NULL);
        if (again) {
            job.step = FORGETTING;
            LOG("unpair: status %d", unpair(&job.address));
        } else {
            start_pairing();
        }
    } else if (!strcmp(text, "yes") || !strcmp(text, "no")) {
        if (job.step != PAIRING || !job.asked) return;
        bool yes = text[0] == 'y';
        LOG("reply: status %d", ssp_reply(&job.address, yes, job.asked, job.code));
        job.asked = 0;
        if (!yes) give_up("Canceled");
    } else if (!strcmp(text, "cancel")) {
        if (job.step) give_up("Canceled");
    } else if (!strcmp(text, "scan")) {
        scan();
    }
}

static void handle(Event *e) {
    bool ours = job.step && !memcmp(&e->address, &job.address, sizeof(Address));
    switch (e->kind) {
    case SCAN_STATE:
        // The Kindle's own scans are reported here too, and find the same.
        if (scanning != (e->state == 1)) SAY(e->state == 1 ? "scanning" : "scanned");
        scanning = e->state == 1;
        break;
    case DEVICE: {
        uint8_t bond = BOND_NONE;
        bond_state(&e->address, &bond);
        SAY("device %s %06x %d %d %s", show(&e->address), (unsigned)e->value, e->type, bond == BONDED, e->name);
        LOG("found %s class %06x type %d bond %d name \"%s\"", show(&e->address), (unsigned)e->value, e->type, bond, e->name);
        break;
    }
    case BOND:
        LOG("bond of %s: status %d state %d", show(&e->address), e->status, e->state);
        if (!ours) break;
        if (job.step == FORGETTING && e->state == BOND_NONE) {
            start_pairing();
        } else if (job.step == PAIRING && e->state == BONDED) {
            job.step = WAITING;
            job.since = time(NULL);
            SAY("paired %s", show(&e->address));
        } else if (job.step == PAIRING && e->state == BOND_NONE) {
            job.step = NOTHING;
            SAY("failed The keyboard did not pair (%d)", e->status);
        }
        break;
    case SSP:
        LOG("question %d from %s, class %x", e->variant, show(&e->address), e->state);
        // Only ever answer for the one that was chosen on the screen.
        if (!ours || job.step != PAIRING) break;
        job.code = e->value;
        if (e->variant == CONSENT) {
            LOG("reply: status %d", ssp_reply(&e->address, true, CONSENT, 0));
        } else if (e->variant == CONFIRM) {
            job.asked = CONFIRM;
            SAY("confirm %06u", (unsigned)e->value);
        } else if (e->variant == SHOW) {
            SAY("type %06u", (unsigned)e->value);
        } else {
            ssp_reply(&e->address, false, e->variant, 0);
            give_up("This keyboard wants a code typed on the Kindle");
        }
        break;
    case PIN: {
        LOG("pin wanted by %s, class %x, long %d", show(&e->address), e->state, e->variant);
        if (!ours || job.step != PAIRING) break;
        // Old keyboards: any code will do, as long as both sides use it.
        uint8_t pin[16] = {0};
        int length = e->variant ? 16 : 4, random = open("/dev/urandom", 0);
        if (random < 0 || read(random, pin, length) != length) return give_up("No random numbers");
        close(random);
        for (int i = 0; i < length; i++) pin[i] = '0' + pin[i] % 10;
        LOG("reply: status %d", set_pin(&e->address, true, length, pin));
        SAY("type %.*s", length, (char *)pin);
        break;
    }
    case PROFILE:
        LOG("profile %d of %s: state %d status %d", e->variant, show(&e->address), e->state, e->status);
        if (e->variant == INPUT_DEVICE && e->state == CONNECTED) {
            SAY("connected %s", show(&e->address));
            if (ours && job.step == WAITING) job.step = NOTHING;
        }
        break;
    }
}

static void on_time(void) {
    long now = time(NULL), waited = now - job.since;
    if (want_scan && now >= scan_after) scan();
    if (job.step == FORGETTING && waited >= 3) start_pairing();
    if (job.step == PAIRING && waited >= 60) give_up("The keyboard did not answer");
    if (job.step == WAITING && waited >= 4 && !job.nudged) {
        // Most keyboards connect by themselves now. Ask for the others.
        job.nudged = true;
        char ask[100];
        snprintf(ask, sizeof ask, "lipc-set-prop com.lab126.btfd Connect %s >&2", show(&job.address));
        (void)!system(ask);
    }
    if (job.step == WAITING && waited >= 25) give_up("Paired, but it did not connect. Press a key on it");
}

int main(int argc, char **argv) {
    (void)argc;
    signal(13 /* SIGPIPE */, (void *)1 /* SIG_IGN */);
    if (pipe(events) || !load() || !connect(argv)) return 1;
    static Callbacks callbacks = {
        sizeof(Callbacks),
        {sizeof(CommonCallbacks), (void *)ignore, on_bond, ignore},
        {sizeof(ClassicCallbacks), on_discovery, (void *)ignore, (void *)ignore, on_device, on_profile, (void *)ignore},
    };
    static SecurityCallbacks security = {sizeof(SecurityCallbacks), on_pin, on_ssp};
    int status = register_callbacks(session, &callbacks);
    LOG("callbacks: status %d", status);
    LOG("security: status %d", register_security(session, &security));
    if (status) {
        SAY("error The Bluetooth service refused (%d)", status);
        close_session(session);
        return 1;
    }
    SAY("ready");
    scan();

    static char input[200];
    size_t have = 0;
    for (;;) {
        struct pollfd fds[2] = {{0, 1 /* POLLIN */, 0}, {events[0], 1, 0}};
        poll(fds, 2, 1000);
        if (fds[1].revents) {
            Event e;
            if (read(events[0], &e, sizeof e) == sizeof e) handle(&e);
        }
        if (fds[0].revents) {
            long n = read(0, input + have, sizeof input - have);
            if (n <= 0) break;
            have += n;
            char *end;
            while ((end = memchr(input, '\n', have))) {
                *end = 0;
                command(input);
                have -= end + 1 - input;
                memmove(input, end + 1, have);
            }
            if (have == sizeof input) have = 0;
        }
        on_time();
    }
    // Leave nothing running in the service, but don't wait for it forever.
    alarm(3);
    if (job.step == PAIRING) cancel_pair(&job.address);
    if (scanning || want_scan) stop_discovery(session);
    close_session(session);
    LOG("closed");
    _exit(0);
}

#ifdef __arm__
__asm__(".globl _start\n.type _start, %function\n_start:\n"
        "mov fp, #0\nmov lr, #0\npop {r1}\nmov r2, sp\npush {r2}\npush {r0}\n"
        "mov r3, #0\npush {r3}\nldr r0, =main\nbl __libc_start_main\nbl _exit\n.ltorg\n");
#endif
