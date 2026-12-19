#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <windows.h>
#include <dbghelp.h>
#include <iostream>
#include <string>
#include <string_view>

#include "dump.h"
static bool isolated() {
    HANDLE token{};
    DWORD app = 0, n = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token) ||
        !GetTokenInformation(token, TokenIsAppContainer, &app, sizeof(app), &n) || app != 1)
        return false;
    BYTE data[4096]{};
    if (!GetTokenInformation(token, TokenCapabilities, data, sizeof(data), &n) ||
        reinterpret_cast<TOKEN_GROUPS *>(data)->GroupCount != 0)
        return false;
    CloseHandle(token);
    BOOL inJob = FALSE;
    return IsProcessInJob(GetCurrentProcess(), nullptr, &inJob) && inJob;
}
static void probe(const char *fixture) {
    HANDLE created = CreateFileW(L"test", GENERIC_WRITE, 0, nullptr, CREATE_NEW, 0, nullptr);
    auto cannotRead = [&](const char *path) {
        std::string file = std::string("..\\") + fixture + path;
        HANDLE h =
            CreateFileA(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, 0, nullptr);
        return h == INVALID_HANDLE_VALUE && GetLastError() == ERROR_ACCESS_DENIED;
    };
    bool denied = cannotRead("\\admin.token") && cannotRead("\\other-project.dmp");
    WSADATA wsa{};
    WSAStartup(MAKEWORD(2, 2), &wsa);
    auto s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    sockaddr_in local{};
    local.sin_family = AF_INET;
    local.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    local.sin_port = htons(7444);
    int rc = connect(s, reinterpret_cast<sockaddr *>(&local), sizeof(local));
    int error = WSAGetLastError();
    std::cout << "{\"status\":\""
              << (denied && created == INVALID_HANDLE_VALUE && rc != 0 &&
                          (error == WSAEACCES || error == WSANOTINITIALISED)
                      ? "isolated"
                      : "failed")
              << "\",\"error\":" << error << "}";
}
int main(int argc, char **argv) {
    SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!isolated() || argc < 3)
        return 1;
    std::string_view mode(argv[1]);
    if (mode == "probe" && argc == 4)
        probe(argv[2]);
    if (mode == "hang")
        Sleep(INFINITE);
    if (mode == "overflow")
        std::cout << std::string((1 << 20) + 1, 'a');
    if (mode == "limits") {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION lim{};
        bool limited = QueryInformationJobObject(nullptr, JobObjectExtendedLimitInformation, &lim,
                                                 sizeof(lim), nullptr) &&
                       lim.BasicLimitInformation.ActiveProcessLimit == 1 &&
                       lim.ProcessMemoryLimit == 1ull << 30 &&
                       lim.BasicLimitInformation.PerProcessUserTimeLimit.QuadPart == 45LL * 10000000;
        if (limited)
            std::cout << "{\"status\":\"limited\"}";
    }
    if (mode != "identity" && mode != "inspect")
        return 0;
    try {
        SymSetOptions(SYMOPT_LOAD_LINES | SYMOPT_UNDNAME | SYMOPT_EXACT_SYMBOLS | SYMOPT_IGNORE_NT_SYMPATH |
                      SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS | SYMOPT_DISABLE_SYMSRV_AUTODETECT);
        if (!SymInitialize(process, ".", FALSE))
            throw Error{"dbghelp_unavailable"};
        std::vector<Input> inputs;
        int n = std::stoi(argv[2]);
        if (n < 0 || n > 128)
            return 1;
        for (int i = 0; i < n; ++i)
            inputs.emplace_back(i);
        if (mode == "identity" && n == 1) {
            auto &in = inputs[0];
            std::cout << "{\"status\":\"matched\",\"kind\":\"" << (in.image ? "image" : "pdb") << "\","
                      << in.id.fields() << "}";
        }
        if (mode == "inspect") {
            try {
                std::cout << inspect(inputs);
            } catch (Error e) {
                if (std::string_view(e.status) == "invalid_file")
                    throw Error{"invalid_dump"};
                throw;
            }
        }
        SymCleanup(process);
    } catch (Error err) {
        std::cout << "{\"status\":\"" << err.status << "\",\"reason\":\"" << err.status << "\"}";
    }
}
