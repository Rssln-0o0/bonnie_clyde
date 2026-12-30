// Local test host. No game process or real ViceHook runtime is involved.
// The runner supplies the SDK declarations and exports only implemented stubs.
#include "sdk.h"
#include <cstdio>
#include <cstring>

static void (*script)();
static KeyboardHandler key;
static void *root;
static HMODULE owner;
static int blocks, texts, calls, loaded, errors, providers, font_draws;
static const char* expected_footer;
static int footers;
static void count_text(const char* text) {
    ++texts;
    if (expected_footer && text && !strcmp(text, expected_footer)) ++footers;
}
void scriptRegister(HMODULE m, void (*f)()) {
    if (script || !m || !f) ++errors;
    owner = m;
    script = f;
}
void scriptUnregister(HMODULE m) {
    if (m != owner) ++errors;
    owner = nullptr;
    script = nullptr;
}
void keyboardHandlerRegister(KeyboardHandler f) {
    if (key) ++errors;
    key = f;
}
void keyboardHandlerUnregister(KeyboardHandler f) {
    if (!key || key != f) ++errors;
    key = nullptr;
}
void scriptWait(DWORD) { SwitchToFiber(root); }
void nativeInit(uint64_t) {}
void nativePush64(uint64_t) {}
uint64_t* nativeCall() { ++calls; static uint64_t result[32]{}; return result; }
BOOL nativeExists(uint64_t) { return TRUE; }
void blockGameInput(uint32_t bits) { if (bits) ++blocks; }
void drawRect(float,float,float,float,uint32_t) {}
void drawText(const char* text,float,float,float,uint32_t,int) { count_text(text); }
void showNotification(const char*) {}
void logLine(const char* line) {
    if (strstr(line,"B&C outfit provider: ViceHook")) providers |= 1;
    if (strstr(line,"B&C vehicle providers: parts ViceHook, plates ViceHook")) providers |= 2;
    if (strstr(line,"Built-in 1.0.2.1")) ++errors;
    if (strstr(line,"Bonnie & Clyde loaded")) ++loaded;
    if (strstr(line,"failed to start") || strstr(line,"initialization refused")) ++errors;
}
BOOL spawnPed(uint64_t,Vector3,float,Ped*) { return FALSE; }
uint32_t getHookVersion() { return 0x000c00; }
uint32_t getGameVersion() { return 1794606036; }
void scriptRegisterAdditionalThread(HMODULE,void (*)()) {}
int pedWornKeys(Ped,VhWornKey*,int) { return 0; }
BOOL pedWornEquip(Ped,const uint8_t*) { return FALSE; }
BOOL pedWornRemove(Ped,uint32_t) { return FALSE; }
int getVehicleParts(Vehicle,uint32_t*,int) { return 0; }
int vehicleModFits(Vehicle,uint32_t) { return 0; }
BOOL addVehiclePart(Vehicle,uint32_t) { return FALSE; }
BOOL removeVehiclePart(Vehicle,uint32_t) { return FALSE; }
BOOL vehiclePlateGet(Vehicle,char*,int) { return FALSE; }
BOOL vehiclePlateSet(Vehicle,const char*) { return FALSE; }
void drawTextFont(const char* text,float,float,float,uint32_t,int,int) { count_text(text); ++font_draws; }
void drawPoly(const float*,int,uint32_t) {}
void drawLine(float,float,float,float,float,uint32_t) {}
void drawImage(int,float,float,float,float,float) {}

static void WINAPI tick(void*) { script(); }
extern "C" __declspec(dllexport) int exercise(const wchar_t* file, int vk, int legacy, const char* footer) {
    expected_footer = footer;
    root = ConvertThreadToFiber(nullptr);
    if (!root) return 1;
    for (int round = 0; round < 10; ++round) {
        calls = blocks = texts = loaded = providers = font_draws = 0;
        auto mod = LoadLibraryW(file);
        if (!mod || !script || !key || mod != owner || errors) return 2;
        void* fiber = CreateFiber(2*1024*1024, tick, nullptr);
        if (!fiber) return 3;
        SwitchToFiber(fiber);
        if (loaded != 1 || errors) return 4;
        int idle = calls;
        for (int i=0;i<120;++i) SwitchToFiber(fiber);
        if (calls != idle || blocks) return 5;
        key(vk,1,0,0,0,0,0);
        footers = 0;
        SwitchToFiber(fiber);
        if (expected_footer && footers != 1) return 12;
        key(vk,1,0,0,0,1,1);
        SwitchToFiber(fiber);
        if (!blocks || !texts) return 6;
        const bool extended = GetProcAddress(GetModuleHandleW(L"ViceHook.dll"), "pedWornKeys") != nullptr;
        if (!legacy && providers != (extended ? 3 : 0)) return 10;
        if (extended != (font_draws > 0)) return 11;
        DeleteFiber(fiber);
        if (!FreeLibrary(mod) || script || key || owner || errors) return 7;
        if (GetModuleHandleW(L"bc_coop.asi")) return 8;
    }
    return ConvertFiberToThread() ? 0 : 9;
}
