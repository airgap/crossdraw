#ifndef UNICODE
#define UNICODE
#endif
#define _WIN32_MSI 500
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <tlhelp32.h>
#include <wchar.h>

static UINT refuse(MSIHANDLE session, const WCHAR *message) {
    MSIHANDLE record = MsiCreateRecord(0);
    if (record) {
        if (MsiRecordSetStringW(record, 0, message) == ERROR_SUCCESS)
            MsiProcessMessage(session, INSTALLMESSAGE_ERROR, record);
        MsiCloseHandle(record);
    }
    return ERROR_INSTALL_FAILURE;
}

static BOOL identity(const WCHAR *path, BY_HANDLE_FILE_INFORMATION *info) {
    HANDLE file = CreateFileW(path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    BOOL ok = GetFileInformationByHandle(file, info);
    CloseHandle(file);
    return ok;
}

// Comparing file IDs also covers short names, junctions and alternate drive letters.
// A portable copy or a second installed version must not block this user's uninstall.
static BOOL matches(DWORD pid, const WCHAR *target) {
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return FALSE;
    WCHAR path[32768];
    DWORD count = ARRAYSIZE(path);
    BOOL ok = QueryFullProcessImageNameW(process, 0, path, &count);
    CloseHandle(process);
    if (!ok) return FALSE;
    if (lstrcmpiW(target, path) == 0) return TRUE;
    BY_HANDLE_FILE_INFORMATION current, image;
    return identity(target, &current) && identity(path, &image)
        && current.dwVolumeSerialNumber == image.dwVolumeSerialNumber
        && current.nFileIndexHigh == image.nFileIndexHigh
        && current.nFileIndexLow == image.nFileIndexLow;
}

static UINT check(MSIHANDLE session, const WCHAR *folder) {
    const WCHAR name[] = L"crossdraw-windows.exe";
    WCHAR target[32768];
    DWORD length = ARRAYSIZE(target) - ARRAYSIZE(name);
    if (MsiGetTargetPathW(session, folder, target, &length) != ERROR_SUCCESS || !length
        || target[length - 1] != L'\\')
        return refuse(session, L"Could not locate the Crossdraw Ink Preview installation.");
    if (wmemcpy_s(target + length, ARRAYSIZE(target) - length, name, ARRAYSIZE(name)))
        return refuse(session, L"Could not resolve the Crossdraw Ink Preview path.");

    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE)
        return refuse(session, L"Could not check for running applications.");
    PROCESSENTRY32W entry = {0};
    entry.dwSize = sizeof(entry);
    BOOL found = Process32FirstW(snapshot, &entry);
    while (found) {
        if (!lstrcmpiW(entry.szExeFile, name) && matches(entry.th32ProcessID, target)) {
            CloseHandle(snapshot);
            return refuse(session, L"Save your drawings, close Crossdraw Ink Preview and retry removal.");
        }
        found = Process32NextW(snapshot, &entry);
    }
    DWORD status = GetLastError();
    CloseHandle(snapshot);
    return status == ERROR_NO_MORE_FILES ? ERROR_SUCCESS
        : refuse(session, L"Could not finish checking for running applications.");
}

__declspec(dllexport) UINT __stdcall CheckCurrent(MSIHANDLE session) {
    return check(session, L"BinaryDir");
}

__declspec(dllexport) UINT __stdcall CheckRetired(MSIHANDLE session) {
    return check(session, L"PriorDir");
}
