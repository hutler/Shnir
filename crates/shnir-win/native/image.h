// Files are data mappings, never loaded as DLLs. No embedded paths are opened.
#pragma once
#include <algorithm>
#include <memory>
#include <vector>
#include <cstring>

struct Error {
    const char *status;
};
struct Mapping {
    const BYTE *base{};
    size_t size{};
    explicit Mapping(const std::wstring &name) {
        HANDLE file =
            CreateFileW(name.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, 0, nullptr);
        if (file == INVALID_HANDLE_VALUE)
            throw Error{"invalid_file"};
        LARGE_INTEGER length{};
        HANDLE map{};
        if (GetFileSizeEx(file, &length) && length.QuadPart > 0 && length.QuadPart <= 1LL << 32)
            map = CreateFileMappingW(file, nullptr, PAGE_READONLY, 0, 0, nullptr);
        CloseHandle(file);
        if (!map)
            throw Error{"invalid_file"};
        base = static_cast<const BYTE *>(MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0));
        CloseHandle(map);
        if (!base)
            throw Error{"invalid_file"};
        size = size_t(length.QuadPart);
    }
    Mapping(const Mapping &) = delete;
    ~Mapping() { UnmapViewOfFile(base); }
    const BYTE *at(size_t offset, size_t n) const {
        if (offset > size || n > size - offset)
            throw Error{"invalid_file"};
        return base + offset;
    }
    template <class T> T get(size_t offset) const {
        T result;
        memcpy(&result, at(offset, sizeof(T)), sizeof(T));
        return result;
    }
};
static std::string hex64(DWORD64 n) {
    char buf[32]{};
    snprintf(buf, sizeof(buf), "0x%llx", n);
    return buf;
}
static std::string safe(std::wstring_view str) {
    std::string value(3 * 240, '\0');
    auto n = WideCharToMultiByte(CP_UTF8, 0, str.data(), int(std::min<size_t>(str.size(), 240)), value.data(),
                                 int(value.size()), nullptr, nullptr);
    if (n > 240) {
        n = 240;
        while (n && (value[n] & 0xc0) == 0x80)
            --n;
    }
    value.resize(n);
    for (size_t i = 0; i < value.size(); i++) {
        auto &c = value[i];
        if (c == ':' && i + 1 < value.size() && value[i + 1] == ':') {
            ++i;
            continue;
        }
        if (c == '\\' || c == '"' || c == ':' || c == '/' || (unsigned char)c < 32 || c == 127)
            c = '_';
    }
    return value;
}
struct Identity {
    GUID guid{};
    DWORD age{};
    explicit operator bool() const { return age && guid != GUID{}; }
    bool operator==(const Identity &other) const { return *this && guid == other.guid && age == other.age; }
    std::string text() const {
        if (!*this)
            return "";
        char id[40]{};
        snprintf(id, sizeof(id), "%08lX%04X%04X%02X%02X%02X%02X%02X%02X%02X%02X", guid.Data1, guid.Data2,
                 guid.Data3, guid.Data4[0], guid.Data4[1], guid.Data4[2], guid.Data4[3], guid.Data4[4],
                 guid.Data4[5], guid.Data4[6], guid.Data4[7]);
        return id;
    }
    std::string fields() const {
        auto id = text();
        return "\"guid\":\"" + id + "\",\"age\":" + std::to_string(age) + ",\"debug_id\":\"" +
               (id.empty() ? "" : id + "-" + std::to_string(age)) + "\"";
    }
    static Identity from(const Mapping &file, size_t rva, size_t size) {
        file.at(rva, size);
        if (size < 24 || file.get<DWORD>(rva) != 0x53445352)
            return {};
        Identity id{file.get<GUID>(rva + 4), file.get<DWORD>(rva + 20)};
        return id ? id : Identity{};
    }
};
struct Image {
    Mapping file;
    Identity id;
    DWORD size{};
    std::vector<IMAGE_SECTION_HEADER> sections;
    std::vector<RUNTIME_FUNCTION> functions;
    const BYTE *read(DWORD64 rva, size_t n) const {
        for (auto &sec : sections) {
            if (rva < sec.VirtualAddress)
                continue;
            auto offset = rva - sec.VirtualAddress;
            if (offset <= sec.SizeOfRawData && n <= sec.SizeOfRawData - offset)
                return file.at(sec.PointerToRawData + offset, n);
        }
        return nullptr;
    }
    explicit Image(const std::wstring &path) : file(path) {
        auto dos = file.get<IMAGE_DOS_HEADER>(0);
        if (dos.e_magic != IMAGE_DOS_SIGNATURE || dos.e_lfanew < 0)
            throw Error{"invalid_file"};
        auto nt = file.get<IMAGE_NT_HEADERS64>(dos.e_lfanew);
        if (nt.Signature != IMAGE_NT_SIGNATURE)
            throw Error{"invalid_file"};
        if (nt.FileHeader.Machine != IMAGE_FILE_MACHINE_AMD64)
            throw Error{"unsupported_architecture"};
        if (nt.OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC ||
            nt.FileHeader.SizeOfOptionalHeader != sizeof(nt.OptionalHeader) ||
            nt.OptionalHeader.NumberOfRvaAndSizes <= IMAGE_DIRECTORY_ENTRY_DEBUG ||
            nt.FileHeader.NumberOfSections > 96)
            throw Error{"invalid_file"};
        size = nt.OptionalHeader.SizeOfImage;
        for (unsigned i = 0; i < nt.FileHeader.NumberOfSections; i++) {
            auto sec =
                file.get<IMAGE_SECTION_HEADER>(dos.e_lfanew + sizeof(nt) + i * sizeof(IMAGE_SECTION_HEADER));
            file.at(sec.PointerToRawData, sec.SizeOfRawData);
            sections.push_back(sec);
        }
        auto dir = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_DEBUG];
        auto debug = read(dir.VirtualAddress, dir.Size);
        if (!debug || dir.Size > 1024 * 1024 || dir.Size % sizeof(IMAGE_DEBUG_DIRECTORY))
            throw Error{"invalid_file"};
        for (size_t i = 0; i < dir.Size; i += sizeof(IMAGE_DEBUG_DIRECTORY)) {
            IMAGE_DEBUG_DIRECTORY entry{};
            memcpy(&entry, debug + i, sizeof(entry));
            if (entry.Type == IMAGE_DEBUG_TYPE_CODEVIEW) {
                id = Identity::from(file, entry.PointerToRawData, entry.SizeOfData);
                if (id)
                    break;
            }
        }
        if (!id)
            throw Error{"invalid_file"};
        dir = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXCEPTION];
        if (dir.Size) {
            auto addr = read(dir.VirtualAddress, dir.Size);
            if (!addr || dir.Size > 64 * 1024 * 1024 || dir.Size % sizeof(RUNTIME_FUNCTION))
                throw Error{"invalid_file"};
            functions.resize(dir.Size / sizeof(RUNTIME_FUNCTION));
            memcpy(functions.data(), addr, dir.Size);
            DWORD previous{};
            for (auto &f : functions) {
                if (f.BeginAddress < previous || f.EndAddress <= f.BeginAddress || f.EndAddress > size)
                    throw Error{"invalid_file"};
                previous = f.BeginAddress;
            }
        }
    }
};
static HANDLE process = GetCurrentProcess();
static Identity loadPdb(const std::string &path, DWORD64 base, DWORD size) {
    if (!SymLoadModuleEx(process, nullptr, path.c_str(), nullptr, base, size, nullptr, 0))
        throw Error{"invalid_file"};
    IMAGEHLP_MODULE64 info{};
    info.SizeOfStruct = sizeof(info);
    if (!SymGetModuleInfo64(process, base, &info) || info.SymType != SymPdb)
        throw Error{"invalid_file"};
    return {info.PdbSig70, info.PdbAge};
}
struct Input {
    std::string name;
    Identity id;
    std::unique_ptr<Image> image;
    explicit Input(int i) : name("input" + std::to_string(i) + ".pdb") {
        std::wstring path(name.begin(), name.end());
        Mapping f(path);
        if (f.get<WORD>(0) == IMAGE_DOS_SIGNATURE) {
            image = std::make_unique<Image>(path);
            id = image->id;
        } else {
            if (memcmp(f.at(0, 24), "Microsoft C/C++ MSF 7.00", 24))
                throw Error{"invalid_file"};
            // Inspect the PDB in isolation before using it at a dump load address.
            constexpr DWORD64 base = 0x100000000;
            id = loadPdb(name, base, 0x1000000);
            if (!SymUnloadModule64(process, base) || !id)
                throw Error{"invalid_file"};
        }
    }
};
