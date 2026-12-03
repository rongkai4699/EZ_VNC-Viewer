// Test only owned message windows and synthetic event structures. No input injection.
#include "LowLevelHook.h"
#include "SuiteKeyboard.h"
#include <cstdio>
#include <cstdlib>
#include <vector>

struct Event { UINT key; DWORD data; };
static std::vector<Event> events;
static void Check(bool ok, const char* message) {
    if (!ok) { std::fprintf(stderr, "FAIL: %s\n", message); std::exit(1); }
}
static LRESULT CALLBACK Window(HWND window, UINT message, WPARAM key, LPARAM data) {
    if (message == SuiteKeyboard::KeyMessage) {
        events.push_back({UINT(key), DWORD(data)});
        return 0;
    }
    return DefWindowProcW(window, message, key, data);
}
static void Pump() {
    MSG message;
    while (PeekMessageW(&message, NULL, 0, 0, PM_REMOVE))
        DispatchMessageW(&message);
}

struct SuiteKeyboardTests {
    static void Run(HWND window) {
        LowLevelHook::g_hwndVNCViewer = window;
        LowLevelHook::SetCaptureEnabled(true);
        KBDLLHOOKSTRUCT key{};
        key.vkCode = VK_RWIN;
        key.scanCode = 0x5c;
        key.flags = LLKHF_EXTENDED;
        Check(!LowLevelHook::ForwardManagedKey(key, true, false), "capture escaped its focus scope");
        Check(!LowLevelHook::ForwardManagedKey(key, false, true), "orphan release was suppressed");
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "right Win down was not captured");
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "repeat was not captured");
        key.flags |= LLKHF_UP;
        Check(LowLevelHook::ForwardManagedKey(key, false, true), "right Win release was lost");
        Pump();
        Check(events.size() == 3, "captured input was duplicated or lost");
        Check((events[0].data & 0xc1000000) == 0x01000000, "extended flag was lost");
        Check((events[1].data & 0x40000000) != 0, "repeat flag was lost");
        Check((events[2].data & 0xc1000000) == 0xc1000000, "release flags were lost");
        Check(((events[0].data >> 16) & 255) == 0x5c, "scan code was lost");

        events.clear();
        key.vkCode = VK_LWIN; key.flags = LLKHF_EXTENDED;
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "left Win down");
        key.vkCode = 'E'; key.scanCode = 0x12; key.flags = 0;
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "Win combination down ordering");
        Check(LowLevelHook::ForwardManagedKey(key, false, true), "Win combination release ordering");
        key.vkCode = VK_LWIN;
        Check(LowLevelHook::ForwardManagedKey(key, false, true), "left Win release");
        Pump();
        Check(events.size() == 4 && events[0].key == VK_LWIN && events[1].key == 'E' &&
            events[2].key == 'E' && events[3].key == VK_LWIN, "Win combination reordered");

        events.clear();
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "focus-loss setup");
        Pump(); events.clear();
        Check(LowLevelHook::ForwardManagedKey(key, false, false), "suppressed press leaked its release locally");
        Pump();
        Check(events.empty() && !LowLevelHook::g_forwarded[VK_LWIN], "focus loss left a captured key held");
        LowLevelHook::SetCaptureEnabled(false);
        Check(!LowLevelHook::ForwardManagedKey(key, true, true), "view-only captured input");
        LowLevelHook::SetCaptureEnabled(true);
        key.vkCode = 'A';
        Check(!LowLevelHook::ForwardManagedKey(key, true, true), "ordinary key would be delivered twice");
        key.vkCode = VK_MEDIA_PLAY_PAUSE;
        Check(LowLevelHook::ForwardManagedKey(key, true, true), "media down was lost");
        Check(LowLevelHook::ForwardManagedKey(key, false, true), "media release was lost");
        Pump();
        Check(events.size() == 2, "media key was duplicated");
        Check(SuiteKeyboard::CaptureKey(VK_TAB, true, false, false), "Alt Tab routing");
        Check(SuiteKeyboard::CaptureKey(VK_ESCAPE, false, true, false), "Ctrl Esc routing");
        Check(SuiteKeyboard::ExtraKeysym(VK_KANA, LANG_KOREAN) == 0xff31, "Korean alias");
        Check(SuiteKeyboard::ExtraKeysym(VK_KANA, LANG_JAPANESE) == 0xff2d, "Japanese alias");
        Check(SuiteKeyboard::ExtraKeysym(VK_VOLUME_UP) == 0x1008ff13, "XF86 volume keysym");
        Check(SuiteKeyboard::ExtraKeysym(VK_F24) == 0, "existing function-key mapping was overridden");
    }
};

int wmain() {
    WNDCLASSW type{};
    type.hInstance = GetModuleHandleW(NULL);
    type.lpfnWndProc = Window;
    type.lpszClassName = L"SuiteKeyboardOwnedTest";
    RegisterClassW(&type);
    HWND window = CreateWindowW(type.lpszClassName, L"Test", 0, 0, 0, 100, 100,
        NULL, NULL, type.hInstance, NULL);
    Check(window != NULL, "create owned hidden message window");
    SuiteKeyboardTests::Run(window);
    DWORD before = 0, after = 0;
    GetProcessHandleCount(GetCurrentProcess(), &before);
    for (int cycle = 0; cycle < 10; ++cycle) {
        Check(LowLevelHook::Initialize(window, window, true, false), "hook failed to initialize");
        Check(LowLevelHook::Release(), "hook failed to stop cleanly");
    }
    GetProcessHandleCount(GetCurrentProcess(), &after);
    Check(after <= before + 1, "hook thread or event handles leaked");
    DestroyWindow(window);
    puts("PASS: keyboard focus/view-only scope, Win order, scan/extended/repeat/release flags, media pairs and ten disabled hook lifecycle cycles");
    return 0;
}
