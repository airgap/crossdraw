#ifndef UNICODE
#define UNICODE
#endif
#define _WIN32_MSI 500
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <msidefs.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#define CHECK(call) do { \
    UINT rc = (call); \
    if (rc != ERROR_SUCCESS) { \
        fprintf(stderr, "%s failed (%u)\n", #call, rc); \
        return 1; \
    } \
} while (0)

// Reopen the file before offering it for installation. A successful import
// alone does not establish which rows and executable the installer will read.
static int verify(int argc, wchar_t **argv) {
    MSIHANDLE db = 0, summary = 0, view = 0, row = 0;
    CHECK(MsiOpenDatabaseW(argv[1], MSIDBOPEN_READONLY, &db));
    CHECK(MsiGetSummaryInformationW(db, NULL, 0, &summary));
    wchar_t code[40];
    DWORD length = ARRAYSIZE(code);
    UINT type = 0;
    CHECK(MsiSummaryInfoGetPropertyW(summary, PID_REVNUMBER, &type, NULL, NULL, code, &length));
    CHECK(MsiCloseHandle(summary));
    if (type != VT_LPSTR || wcscmp(code, argv[2])) {
        fprintf(stderr, "Installer package ID changed during readback\n");
        return 1;
    }

    for (int i = 3; i < argc; i++) {
        wchar_t table[64];
        size_t len = wcslen(argv[i]);
        if (len <= 4 || len - 4 >= ARRAYSIZE(table) || wcscmp(argv[i] + len - 4, L".idt")) {
            fprintf(stderr, "Invalid table filename\n");
            return 1;
        }
        if (wmemcpy_s(table, ARRAYSIZE(table), argv[i], len - 4)) {
            fprintf(stderr, "Could not copy the installer table name\n");
            return 1;
        }
        table[len - 4] = 0;
        CHECK(MsiDatabaseExportW(db, table, L"check", argv[i]));
    }

    CHECK(MsiDatabaseOpenViewW(db, L"SELECT `Data` FROM `_Streams` WHERE `Name`='app.cab'", &view));
    CHECK(MsiViewExecute(view, 0));
    CHECK(MsiViewFetch(view, &row));
    FILE *expected = NULL;
    if (fopen_s(&expected, "app.cab", "rb")) {
        fprintf(stderr, "Could not reopen the original cabinet\n");
        return 1;
    }
    char before[16384], after[16384];
    for (;;) {
        DWORD n = sizeof(after);
        CHECK(MsiRecordReadStream(row, 1, after, &n));
        if (!n) break;
        if (fread(before, 1, n, expected) != n || memcmp(before, after, n)) {
            fprintf(stderr, "Installer cabinet differs from the source\n");
            return 1;
        }
    }
    if (fgetc(expected) != EOF || ferror(expected)) {
        fprintf(stderr, "Installer cabinet is incomplete\n");
        return 1;
    }
    fclose(expected);
    CHECK(MsiCloseHandle(row));
    CHECK(MsiViewClose(view));
    CHECK(MsiCloseHandle(view));
    CHECK(MsiCloseHandle(db));
    return 0;
}

int wmain(int argc, wchar_t **argv) {
    if (argc < 4) {
        fprintf(stderr, "Usage: mkdb output.msi package-guid table.idt ...\n");
        return 2;
    }
    MSIHANDLE db = 0, summary = 0, view = 0;
    CHECK(MsiOpenDatabaseW(argv[1], MSIDBOPEN_CREATE, &db));
    CHECK(MsiGetSummaryInformationW(db, NULL, 12, &summary));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_TITLE, VT_LPSTR, 0, NULL, L"Installation Database"));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_SUBJECT, VT_LPSTR, 0, NULL, L"Crossdraw Ink Preview x64"));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_AUTHOR, VT_LPSTR, 0, NULL, L"Crossdraw"));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_TEMPLATE, VT_LPSTR, 0, NULL, L"x64;1033"));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_REVNUMBER, VT_LPSTR, 0, NULL, argv[2]));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_PAGECOUNT, VT_I4, 500, NULL, NULL));
    CHECK(MsiSummaryInfoSetPropertyW(summary, PID_WORDCOUNT, VT_I4,
          msidbSumInfoSourceTypeCompressed | msidbSumInfoSourceTypeLUAPackage, NULL, NULL));
    CHECK(MsiSummaryInfoPersist(summary));
    CHECK(MsiCloseHandle(summary));

    for (int i = 3; i < argc; i++) {
        wprintf(L"Import %ls\n", argv[i]);
        CHECK(MsiDatabaseImportW(db, L".", argv[i]));
    }
    CHECK(MsiDatabaseOpenViewW(db, L"INSERT INTO `_Streams` (`Name`,`Data`) VALUES (?,?)", &view));
    MSIHANDLE row = MsiCreateRecord(2);
    if (!row) {
        fprintf(stderr, "Could not create a cabinet record\n");
        return 1;
    }
    CHECK(MsiRecordSetStringW(row, 1, L"app.cab"));
    CHECK(MsiRecordSetStreamW(row, 2, L"app.cab"));
    CHECK(MsiViewExecute(view, row));
    CHECK(MsiViewClose(view));
    CHECK(MsiCloseHandle(view));
    CHECK(MsiCloseHandle(row));
    CHECK(MsiDatabaseCommit(db));
    CHECK(MsiCloseHandle(db));
    return verify(argc, argv);
}
