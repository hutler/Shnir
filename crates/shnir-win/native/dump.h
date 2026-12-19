#pragma once
#include "image.h"
#include <sstream>

// Copy fixed-width fields out of packed records. Every referenced range is
// checked in the file mapping, even if the corresponding count looks valid.
struct Dump {
    Mapping file{L"crash.dmp"};
    MINIDUMP_HEADER header = file.get<MINIDUMP_HEADER>(0);
    MINIDUMP_LOCATION_DESCRIPTOR stream(ULONG type) const {
        for (ULONG i = 0; i < header.NumberOfStreams; ++i) {
            auto dir =
                file.get<MINIDUMP_DIRECTORY>(header.StreamDirectoryRva + i * sizeof(MINIDUMP_DIRECTORY));
            file.at(dir.Location.Rva, dir.Location.DataSize);
            if (dir.StreamType == type)
                return dir.Location;
        }
        throw Error{"invalid_dump"};
    }
    template <class T> T read(ULONG kind) const {
        auto location = stream(kind);
        if (location.DataSize < sizeof(T))
            throw Error{"invalid_dump"};
        return file.get<T>(location.Rva);
    }
    template <class T> std::vector<T> list(ULONG kind, ULONG cap) const {
        auto location = stream(kind);
        ULONG n = file.get<ULONG>(location.Rva);
        if (!n || n > cap || location.DataSize < sizeof(ULONG) + n * sizeof(T))
            throw Error{"invalid_dump"};
        std::vector<T> result(n);
        memcpy(result.data(), file.at(location.Rva + sizeof(ULONG), n * sizeof(T)), n * sizeof(T));
        return result;
    }
    std::string filename(DWORD rva) {
        DWORD n = file.get<DWORD>(rva);
        if (n > 65534 || n % 2)
            throw Error{"invalid_dump"};
        auto start = file.at(rva + sizeof(DWORD), n);
        std::wstring name(n / 2, 0);
        if (n)
            memcpy(name.data(), start, n);
        name.erase(0, name.find_last_of(L"/\\:") + 1);
        return safe(name);
    }
};
struct Module {
    std::string name;
    Identity id;
    DWORD64 base{};
    DWORD size{};
    bool project{}, symbols{};
    Image *image{};
    bool contains(DWORD64 pc) const { return pc >= base && pc - base < size; }
};
struct Session {
    Dump dump;
    MINIDUMP_EXCEPTION_STREAM fault{};
    CONTEXT context{};
    MINIDUMP_MEMORY_DESCRIPTOR stack{};
    std::vector<Module> modules;
    std::vector<std::unique_ptr<Image>> local;
    Session() {
        auto &header = dump.header;
        if (header.Signature != MINIDUMP_SIGNATURE || (header.Version & 0xffff) != MINIDUMP_VERSION ||
            header.NumberOfStreams > 256)
            throw Error{"invalid_dump"};
        auto system = dump.read<MINIDUMP_SYSTEM_INFO>(SystemInfoStream);
        if (system.ProcessorArchitecture != PROCESSOR_ARCHITECTURE_AMD64)
            throw Error{"unsupported_architecture"};
        fault = dump.read<MINIDUMP_EXCEPTION_STREAM>(ExceptionStream);
        auto loc = fault.ThreadContext;
        dump.file.at(loc.Rva, loc.DataSize);
        if (loc.DataSize < sizeof(CONTEXT))
            throw Error{"invalid_dump"};
        context = dump.file.get<CONTEXT>(loc.Rva);
        if ((context.ContextFlags & CONTEXT_CONTROL) != CONTEXT_CONTROL || !context.Rip)
            throw Error{"invalid_dump"};
        bool found = false;
        for (auto &thread : dump.list<MINIDUMP_THREAD>(ThreadListStream, 8192)) {
            if (thread.ThreadId == fault.ThreadId) {
                if (found)
                    throw Error{"invalid_dump"};
                stack = thread.Stack;
                found = true;
            }
        }
        if (!found)
            throw Error{"invalid_dump"};
        // A valid context may be all that survived a truncated stack capture.
        if (stack.Memory.DataSize)
            dump.file.at(stack.Memory.Rva, stack.Memory.DataSize);
        for (auto &raw : dump.list<MINIDUMP_MODULE>(ModuleListStream, 2048)) {
            auto cv = raw.CvRecord;
            Module m{dump.filename(raw.ModuleNameRva), Identity::from(dump.file, cv.Rva, cv.DataSize),
                     raw.BaseOfImage, raw.SizeOfImage};
            if (!m.base || !m.size || m.base > UINT64_MAX - m.size)
                throw Error{"invalid_dump"};
            for (auto &other : modules)
                if (m.contains(other.base) || other.contains(m.base))
                    throw Error{"invalid_dump"};
            modules.push_back(std::move(m));
        }
    }
    Module *module(DWORD64 pc) {
        for (auto &m : modules)
            if (m.contains(pc))
                return &m;
        return nullptr;
    }
    void bind(std::vector<Input> &inputs) {
        // Only these fixed Windows images, and only the exact RSDS identity.
        // Never open the path or even the basename carried in a dump.
        wchar_t sys[MAX_PATH]{};
        auto n = GetSystemDirectoryW(sys, MAX_PATH);
        if (n && n < MAX_PATH)
            for (auto suffix : {L"\\kernelbase.dll", L"\\kernel32.dll", L"\\ntdll.dll"}) {
                try {
                    local.push_back(std::make_unique<Image>(std::wstring(sys) + suffix));
                } catch (Error) {
                } // An OS update may have replaced an image.
            }
        for (auto &m : modules) {
            for (auto &os : local)
                if (os->id == m.id && os->size == m.size)
                    m.image = os.get();
            if (m.image)
                continue;
            m.project = (&m == &modules.front() && m.name.size() >= 4 &&
                         !_stricmp(m.name.c_str() + m.name.size() - 4, ".exe"));
            for (auto &in : inputs)
                if (in.id == m.id) {
                    if (in.image) {
                        if (in.image->size != m.size)
                            throw Error{"image_mismatch"};
                        m.image = in.image.get();
                    } else if (!m.symbols) {
                        if (!(loadPdb(in.name, m.base, m.size) == m.id))
                            throw Error{"symbols_mismatch"};
                        m.symbols = true;
                    }
                    m.project = true;
                }
        }
    }
};
// StackWalk64 has no callback cookie. Use one session per single-threaded worker.
static Session *session;
static BOOL CALLBACK readMemory(HANDLE, DWORD64 addr, PVOID out, DWORD len, LPDWORD read) {
    auto &s = session->stack;
    auto delta = addr - s.StartOfMemoryRange;
    const BYTE *p = nullptr;
    if (addr >= s.StartOfMemoryRange && delta < s.Memory.DataSize) {
        len = std::min<DWORD>(len, s.Memory.DataSize - DWORD(delta));
        p = session->dump.file.at(s.Memory.Rva + delta, len);
    } else if (auto *m = session->module(addr); m && m->image) {
        p = m->image->read(addr - m->base, len);
    }
    if (!p)
        return FALSE;
    memcpy(out, p, len);
    if (read)
        *read = len;
    return TRUE;
}
static PVOID CALLBACK runtimeEntry(HANDLE, DWORD64 pc) {
    auto m = session->module(pc);
    if (!m || !m->image)
        return nullptr;
    auto &f = m->image->functions;
    auto rva = pc - m->base;
    auto it =
        std::upper_bound(f.begin(), f.end(), rva, [](auto x, const auto &y) { return x < y.BeginAddress; });
    if (it == f.begin() || rva >= (--it)->EndAddress)
        return nullptr;
    return &*it;
}
static DWORD64 CALLBACK baseAddress(HANDLE, DWORD64 pc) {
    auto m = session->module(pc);
    return m && m->image ? m->base : 0;
}
static std::string frameLine(Module &m, DWORD64 pc, bool &exact) {
    std::string line;
    std::string quality = "address";
    if (m.symbols) {
        SYMBOL_INFO_PACKAGEW symbol{};
        symbol.si.SizeOfStruct = sizeof(SYMBOL_INFOW);
        symbol.si.MaxNameLen = MAX_SYM_NAME;
        IMAGEHLP_LINEW64 src{};
        src.SizeOfStruct = sizeof(src);
        DWORD disp{};
        if (SymFromAddrW(process, pc, nullptr, &symbol.si) && symbol.si.ModBase == m.base) {
            auto name = safe({symbol.si.Name, std::min<ULONG>(symbol.si.NameLen, MAX_SYM_NAME)});
            line += ",\"function\":\"" + name + "\"";
            quality = "function";
            if (SymGetLineFromAddrW64(process, pc, &disp, &src) && src.FileName && src.LineNumber &&
                src.Address >= symbol.si.Address && src.Address <= pc) {
                std::wstring_view path(src.FileName);
                auto file = safe(path.substr(path.find_last_of(L"\\/:") + 1));
                line += ",\"file\":\"" + file + "\",\"line\":" + std::to_string(src.LineNumber);
                quality = "line";
                exact = true;
            }
        }
    }
    return "{\"module\":\"" + m.name + "\"," + m.id.fields() + ",\"rva\":" + std::to_string(pc - m.base) +
           ",\"project\":" + (m.project ? "true" : "false") + ",\"quality\":\"" + quality + "\"" + line + "}";
}
static std::string inspect(std::vector<Input> &inputs) {
    Session s;
    session = &s;
    s.bind(inputs);
    auto &ctx = s.context;
    STACKFRAME64 stack{};
    stack.AddrPC = {ctx.Rip, 0, AddrModeFlat};
    stack.AddrFrame = {ctx.Rbp, 0, AddrModeFlat};
    stack.AddrStack = {ctx.Rsp, 0, AddrModeFlat};
    std::ostringstream result;
    result << "{\"exception_code\":\"" << hex64(s.fault.ExceptionRecord.ExceptionCode)
           << "\",\"thread_id\":" << s.fault.ThreadId << ",\"modules\":[";
    bool first = true;
    for (auto &m : s.modules) {
        if (!first)
            result << ',';
        first = false;
        result << "{\"module\":\"" << m.name << "\"," << m.id.fields() << ",\"base\":\"" << hex64(m.base)
               << "\",\"size\":" << m.size << "}";
    }
    result << "],\"frames\":[";
    bool project = false, exact = false, symbols = false, complete = false;
    DWORD64 pc = ctx.Rip, sp = ctx.Rsp;
    int count = 0;
    for (int n = 0; n < 65 && count < 64; n++) {
        // A caller PC points one byte beyond the call instruction.
        DWORD64 lookup = pc - (count ? 1 : 0);
        auto m = s.module(lookup);
        if (!m)
            break;
        if (count)
            result << ',';
        bool line = false;
        result << frameLine(*m, lookup, line);
        if (m->project && !project) {
            project = true;
            exact = line;
            symbols = m->symbols;
        }
        count++;
        if (!m->image || !s.stack.Memory.DataSize)
            break;
        auto next = [&]() {
            return StackWalk64(IMAGE_FILE_MACHINE_AMD64, process, GetCurrentThread(), &stack, &ctx,
                               readMemory, runtimeEntry, baseAddress, nullptr);
        };
        if (!next())
            break;
        if (n == 0 && stack.AddrPC.Offset == pc && !next())
            break;
        if (!stack.AddrPC.Offset) {
            complete = true;
            break;
        }
        if (stack.AddrStack.Offset <= sp)
            break;
        pc = stack.AddrPC.Offset;
        sp = stack.AddrStack.Offset;
    }
    bool mismatch = std::any_of(inputs.begin(), inputs.end(), [&](auto &in) {
        return !in.image && std::none_of(s.modules.begin(), s.modules.end(),
                                         [&](const Module &m) { return m.id == in.id; });
    });
    const char *reason = !project   ? "project_frame_missing"
                         : exact    ? "ok"
                         : symbols  ? "line_missing"
                         : mismatch ? "symbols_mismatch"
                                    : "symbols_missing";
    result << "],\"stack_complete\":" << (complete ? "true" : "false") << ",\"status\":\""
           << (exact ? "complete" : "partial") << "\",\"reason\":\"" << reason << "\"}";
    return result.str();
}
