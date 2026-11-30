# Notes for agents working on rinee

## Pre-release policy

rinee has no public release yet, so nobody depends on its past behavior.
Until the first public release:

- Don't add backward-compatibility layers, migrations, legacy fallbacks or
  deprecated behavior unless a maintainer explicitly asks for one.
- Change or remove a feature cleanly. Delete the code, tests and
  documentation it leaves unused rather than keeping them "just in case".
- Don't worry about documents, files or settings written by an earlier
  build. They don't need to keep opening or behaving as they did.
