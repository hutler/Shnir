// Test-only reader for the fixed, locally generated fixture. Never feed untrusted data.
#include <windows.h>
#include <dbghelp.h>
#include <dbgeng.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <vector>

using Microsoft::WRL::ComPtr;
constexpr DWORD options = SYMOPT_LOAD_LINES | SYMOPT_UNDNAME | SYMOPT_EXACT_SYMBOLS |
    SYMOPT_IGNORE_NT_SYMPATH | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS |
    SYMOPT_DISABLE_SYMSRV_AUTODETECT;

static void check(bool ok, const char* message) {
    if (!ok) {
        std::fprintf(stderr, "%s (last Win32 error: %lu)\n", message, GetLastError());
        std::exit(1);
    }
}

// Independent reference path: let the Windows debugging engine open the dump
// and locate the exception itself instead of passing in our computed address.
static void reference(DWORD64 pc, ULONG expectedLine) {
    ComPtr<IDebugClient> client;
    ComPtr<IDebugControl> control;
    ComPtr<IDebugSymbols> symbols;
    check(SUCCEEDED(DebugCreate(IID_PPV_ARGS(client.GetAddressOf()))), "DebugCreate");
    check(SUCCEEDED(client.As(&control)) && SUCCEEDED(client.As(&symbols)), "DbgEng interfaces");
    check(SUCCEEDED(symbols->SetSymbolOptions(options)) &&
          SUCCEEDED(symbols->SetSymbolPath(".")) &&
          SUCCEEDED(symbols->SetImagePath(".")), "DbgEng local symbols");
    check(SUCCEEDED(client->OpenDumpFile("fixture.dmp")) &&
          SUCCEEDED(control->WaitForEvent(0, 15000)), "DbgEng open");
    DEBUG_LAST_EVENT_INFO_EXCEPTION event{};
    ULONG type, pid, tid;
    check(SUCCEEDED(control->GetLastEventInformation(&type, &pid, &tid, &event,
          sizeof(event), nullptr, nullptr, 0, nullptr)) && type == DEBUG_EVENT_EXCEPTION &&
          event.ExceptionRecord.ExceptionCode == EXCEPTION_ILLEGAL_INSTRUCTION &&
          event.ExceptionRecord.ExceptionAddress == pc, "DbgEng exception");
    char name[512]{}, file[1024]{};
    ULONG line{};
    check(symbols->GetNameByOffset(pc, name, sizeof(name), nullptr, nullptr) == S_OK &&
          std::strstr(name, "!crashSite") != nullptr, "DbgEng function");
    check(symbols->GetLineByOffset(pc, &line, file, sizeof(file), nullptr, nullptr) == S_OK &&
          std::filesystem::path(file).filename() == "fixture.cpp" && line == expectedLine,
          "DbgEng source line");
    check(SUCCEEDED(client->EndSession(DEBUG_END_PASSIVE)), "DbgEng close");
}

template<typename T>
static T* stream(std::vector<char>& data, ULONG id) {
    void* ptr{};
    ULONG size{};
    check(MiniDumpReadDumpStream(data.data(), id, nullptr, &ptr, &size) && size >= sizeof(T),
          "MiniDumpReadDumpStream");
    return static_cast<T*>(ptr);
}

struct CodeView {
    DWORD signature;
    GUID guid;
    DWORD age;
};

int main(int argc, char** argv) {
    check(argc == 2, "expected source line required");
    const ULONG expectedLine = std::strtoul(argv[1], nullptr, 10);
    check(expectedLine != 0, "source line");
    std::ifstream input("fixture.dmp", std::ios::binary | std::ios::ate);
    const auto size = input.tellg();
    check(size > 0 && size <= 64 * 1024 * 1024, "fixture dump length");
    std::vector<char> data(static_cast<size_t>(size));
    check(input.seekg(0).read(data.data(), size).good(), "read dump");
    const auto& exception = stream<MINIDUMP_EXCEPTION_STREAM>(data, ExceptionStream)->ExceptionRecord;
    check(exception.ExceptionCode == EXCEPTION_ILLEGAL_INSTRUCTION, "exception code");
    const auto pc = exception.ExceptionAddress;
    const auto* modules = stream<MINIDUMP_MODULE_LIST>(data, ModuleListStream);
    const MINIDUMP_MODULE* module{};
    for (ULONG i = 0; i < modules->NumberOfModules; ++i) {
        const auto& m = modules->Modules[i];
        if (pc >= m.BaseOfImage && pc - m.BaseOfImage < m.SizeOfImage) module = &m;
    }
    check(module && module->CvRecord.DataSize >= sizeof(CodeView) &&
          module->CvRecord.Rva <= data.size() - sizeof(CodeView), "module RSDS range");
    CodeView cv{};
    std::memcpy(&cv, data.data() + module->CvRecord.Rva, sizeof(cv));
    check(std::memcmp(&cv.signature, "RSDS", 4) == 0, "RSDS");
    wchar_t guid[40]{};
    check(StringFromGUID2(cv.guid, guid, 40) != 0, "GUID");
    std::printf("{\"module\":\"fixture.exe\",\"guid\":\"%ls\",\"age\":%lu,\"rva\":\"0x%llx\",",
                guid, cv.age, pc - module->BaseOfImage);
    if (!std::filesystem::exists("fixture.pdb")) {
        std::puts("\"status\":\"symbols_missing\"}");
        return 0;
    }

    // Load only the candidate PDB. No path from the dump is passed to the OS.
    HANDLE process = GetCurrentProcess();
    SymSetOptions(options);
    check(SymInitialize(process, ".", FALSE), "SymInitialize");
    check(SymLoadModuleEx(process, nullptr, "fixture.pdb", nullptr,
          module->BaseOfImage, module->SizeOfImage, nullptr, 0) != 0, "SymLoadModuleEx");
    IMAGEHLP_MODULE64 info{};
    info.SizeOfStruct = sizeof(info);
    check(SymGetModuleInfo64(process, pc, &info) && info.SymType == SymPdb, "PDB identity");
    wchar_t candidate[40]{};
    check(StringFromGUID2(info.PdbSig70, candidate, 40) != 0, "candidate GUID");
    std::printf("\"candidate_guid\":\"%ls\",\"candidate_age\":%lu,", candidate, info.PdbAge);
    if (cv.guid != info.PdbSig70 || cv.age != info.PdbAge) {
        SymCleanup(process);
        std::puts("\"status\":\"symbols_mismatch\"}");
        return 0;
    }

    SYMBOL_INFO_PACKAGE symbol{};
    symbol.si.SizeOfStruct = sizeof(SYMBOL_INFO);
    symbol.si.MaxNameLen = MAX_SYM_NAME;
    DWORD displacement{};
    IMAGEHLP_LINE64 line{};
    line.SizeOfStruct = sizeof(line);
    check(SymFromAddr(process, pc, nullptr, &symbol.si) &&
          std::strcmp(symbol.si.Name, "crashSite") == 0, "DbgHelp function");
    check(SymGetLineFromAddr64(process, pc, &displacement, &line), "get line");
    check(std::filesystem::path(line.FileName).filename() == "fixture.cpp" &&
          line.LineNumber == expectedLine, "DbgHelp source line");
    check(SymCleanup(process) != FALSE, "SymCleanup");
    reference(pc, expectedLine);
    std::printf("\"status\":\"matched\",\"function\":\"crashSite\","
                "\"file\":\"fixture.cpp\",\"line\":%lu,\"reference\":\"DbgEng\"}\n", line.LineNumber);
}
