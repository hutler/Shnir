// Only this synthetic process writes a dump. No WER or system settings are changed.
#include <windows.h>
#include <dbghelp.h>
#include <intrin.h>

static bool captured;

static int saveDump(EXCEPTION_POINTERS* error) {
    if (error->ExceptionRecord->ExceptionCode != EXCEPTION_ILLEGAL_INSTRUCTION)
        return EXCEPTION_CONTINUE_SEARCH;
    HANDLE file = CreateFileW(L"fixture.dmp", GENERIC_WRITE, 0, nullptr, CREATE_NEW, 0, nullptr);
    if (file != INVALID_HANDLE_VALUE) {
        MINIDUMP_EXCEPTION_INFORMATION info{GetCurrentThreadId(), error, FALSE};
        captured = MiniDumpWriteDump(GetCurrentProcess(), GetCurrentProcessId(), file,
                                     MiniDumpNormal, &info, nullptr, nullptr) != FALSE;
        CloseHandle(file);
    }
    return EXCEPTION_EXECUTE_HANDLER;
}

__declspec(noinline) void crashSite() {
    volatile int marker = BUILD_VARIANT; // Distinct entry and fault instruction addresses.
    __ud2(); // EXPECTED_CRASH
}

int main() {
    volatile int variant = BUILD_VARIANT;
    __try {
        if (variant != 0) crashSite();
    } __except (saveDump(GetExceptionInformation())) {
        return captured ? 0 : 1;
    }
    return 2;
}
