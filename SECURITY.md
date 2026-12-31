# Security

Hampa is pre-1.0. Profile JSON (settings, bookmarks, history, reading
list, session) is stored in a Windows DPAPI envelope for the current
user; exports the user explicitly saves are plaintext and the UI warns
before writing them.

Report vulnerabilities privately through GitHub Security Advisories on
this repository instead of a public issue. Include the Hampa version
(`hampa --version`), Windows version, and steps to reproduce. Please do
not include real profile data, cookies, or credentials in a report.
