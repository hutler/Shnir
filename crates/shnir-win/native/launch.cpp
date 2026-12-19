// Trusted launcher. No parsing and no process-global changes to ACLs, environment or cwd.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <sddl.h>
#include <userenv.h>
#include <string>
#include <vector>

namespace {
struct Handle {
    HANDLE value{};
    ~Handle() {
        if (value)
            CloseHandle(value);
    }
};
struct Package {
    PSID sid{};
    ~Package() {
        if (sid)
            FreeSid(sid);
    }
};
struct Local {
    void *p{};
    ~Local() {
        if (p)
            LocalFree(p);
    }
};
struct Attributes {
    PPROC_THREAD_ATTRIBUTE_LIST ptr{};
    ~Attributes() {
        if (ptr)
            DeleteProcThreadAttributeList(ptr);
    }
};
} // namespace
extern "C" DWORD prepare_job(const wchar_t *dir, const wchar_t *name) try {
    Package package;
    if (FAILED(DeriveAppContainerSidFromAppContainerName(name, &package.sid)))
        return 1;
    Handle token;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token.value))
        return 1;
    DWORD size{};
    GetTokenInformation(token.value, TokenUser, nullptr, 0, &size);
    std::vector<unsigned char> bytes(size);
    if (!GetTokenInformation(token.value, TokenUser, bytes.data(), size, &size))
        return 1;
    Local user, app, sd;
    if (!ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER *>(bytes.data())->User.Sid,
                                reinterpret_cast<LPWSTR *>(&user.p)) ||
        !ConvertSidToStringSidW(package.sid, reinterpret_cast<LPWSTR *>(&app.p)))
        return 1;
    std::wstring acl = L"D:P(A;OICI;FA;;;";
    acl += static_cast<LPCWSTR>(user.p);
    acl += L")(A;OICI;GRGX;;;";
    acl += static_cast<LPCWSTR>(app.p);
    acl += L")";
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(), SDDL_REVISION_1, &sd.p, nullptr))
        return 1;
    SECURITY_ATTRIBUTES sa{sizeof(sa), sd.p, FALSE};
    return CreateDirectoryW(dir, &sa) ? 0 : 1;
} catch (...) {
    return 1;
}

extern "C" int launch_job(const wchar_t *dir, const wchar_t *name, const wchar_t *cmd, char *out, DWORD len,
                          DWORD timeout) try {
    Package package;
    if (FAILED(DeriveAppContainerSidFromAppContainerName(name, &package.sid)))
        return -2;

    struct Profile {
        const wchar_t *name;
        ~Profile() { DeleteAppContainerProfile(name); }
    };
    Package generated;
    auto hr = CreateAppContainerProfile(name, name, name, nullptr, 0, &generated.sid);
    if (FAILED(hr))
        return -2;
    Profile lifetime{name};
    if (!EqualSid(generated.sid, package.sid))
        return -2;
    SECURITY_CAPABILITIES caps{package.sid, nullptr, 0, 0};
    Handle reader, writer, job;
    SECURITY_ATTRIBUTES sa{sizeof(sa), nullptr, TRUE};
    if (!CreatePipe(&reader.value, &writer.value, &sa, 64 * 1024) ||
        !SetHandleInformation(reader.value, HANDLE_FLAG_INHERIT, 0))
        return -2;
    job.value = CreateJobObjectW(nullptr, nullptr);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION lim{};
    lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE |
                                           JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY |
                                           JOB_OBJECT_LIMIT_PROCESS_TIME;
    lim.BasicLimitInformation.PerProcessUserTimeLimit.QuadPart = 45LL * 10000000;
    lim.BasicLimitInformation.ActiveProcessLimit = 1;
    lim.ProcessMemoryLimit = 1ull << 30;
    if (!job.value ||
        !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &lim, sizeof(lim)))
        return -2;
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(nullptr, 4, 0, &size);
    std::vector<unsigned char> buffer(size);
    auto list = reinterpret_cast<PPROC_THREAD_ATTRIBUTE_LIST>(buffer.data());
    if (!InitializeProcThreadAttributeList(list, 4, 0, &size))
        return -2;
    Attributes attributes{list};
    DWORD policy = PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT;
    if (!UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps, sizeof(caps),
                                   nullptr, nullptr) ||
        !UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, &policy,
                                   sizeof(policy), nullptr, nullptr) ||
        !UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &writer.value, sizeof(HANDLE),
                                   nullptr, nullptr) ||
        !UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST, &job.value, sizeof(HANDLE),
                                   nullptr, nullptr))
        return -2;
    STARTUPINFOEXW si{};
    si.StartupInfo.cb = sizeof(si);
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdOutput = writer.value;
    si.lpAttributeList = list;
    PROCESS_INFORMATION process{};
    std::wstring args(cmd);
    std::wstring program = std::wstring(dir) + L"\\shnir-worker.exe";
    wchar_t root[MAX_PATH]{};
    auto length = GetSystemWindowsDirectoryW(root, MAX_PATH);
    if (!length || length >= MAX_PATH)
        return -2;
    std::wstring env = std::wstring(L"SystemRoot=") + root;
    for (auto key : {L"USERPROFILE", L"LOCALAPPDATA", L"APPDATA", L"TEMP", L"TMP"}) {
        wchar_t value[MAX_PATH]{};
        auto chars = GetEnvironmentVariableW(key, value, MAX_PATH);
        if (chars >= MAX_PATH)
            return -2;
        if (chars) {
            env.push_back(0);
            env += key;
            env += L"=";
            env += value;
        }
    }
    env.push_back(0);
    if (!CreateProcessW(program.c_str(), args.data(), nullptr, nullptr, TRUE,
                        EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                        env.data(), dir, &si.StartupInfo, &process))
        return -2;
    Handle child{process.hProcess}, thread{process.hThread};
    struct EnsureStopped {
        HANDLE child, job;
        ~EnsureStopped() {
            if (WaitForSingleObject(child, 0) != WAIT_OBJECT_0) {
                TerminateJobObject(job, 1);
                WaitForSingleObject(child, 2000);
            }
        }
    } stop{child.value, job.value};
    CloseHandle(writer.value);
    writer.value = nullptr;
    auto start = GetTickCount64();
    DWORD n = 0;
    for (;;) {
        if (GetTickCount64() - start >= timeout)
            return -1;
        auto rc = WaitForSingleObject(child.value, 5);
        DWORD ready = 0;
        if (!PeekNamedPipe(reader.value, nullptr, 0, nullptr, &ready, nullptr) &&
            GetLastError() != ERROR_BROKEN_PIPE)
            return 0;
        if (ready) {
            DWORD read = 0;
            if (ready > len - n || !ReadFile(reader.value, out + n, ready, &read, nullptr))
                return 0;
            n += read;
        } else if (rc == WAIT_OBJECT_0) {
            DWORD exitCode{};
            if (!GetExitCodeProcess(child.value, &exitCode) || exitCode)
                return 0;
            return int(n);
        } else if (rc != WAIT_TIMEOUT)
            return 0;
    }
} catch (...) {
    return -2;
}
