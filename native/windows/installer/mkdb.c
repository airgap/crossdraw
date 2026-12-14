#ifndef UNICODE
#define UNICODE
#endif
#define _WIN32_MSI 500
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <msidefs.h>
#include <stdio.h>

#define CHECK(call) do { \
    UINT rc = (call); \
    if (rc != ERROR_SUCCESS) { \
        fprintf(stderr, "%s failed (%u)\n", #call, rc); \
        return 1; \
    } \
} while (0)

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
    return 0;
}
