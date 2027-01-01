# Good first issues

Small, real tasks. Say in an issue that you are taking one, so that nobody does it twice. How to
work and test is in [CONTRIBUTING.md](../CONTRIBUTING.md).

## 1. A converter for another measured room

- **File:** `tools/make_rooms.py`, which today converts two WDR control rooms
- **Goal:** add a room from another collection that may be shared, such as the
  [Surrey listening room](https://github.com/IoSR-Surrey/IoSR_ListeningRoom_BRIRs): two front
  loudspeakers, head facing forward, level kept between the speakers. Do not commit any recording.
- **Done when:** one command downloads it, checks it and makes a file that the plug-in loads, and its
  JSON file carries the credit and licence that the source asks for.

## 2. Describe the room file format

- **File:** new, `docs/room-format.md`
- **Goal:** write down what `crates/headstage-rooms/src/lib.rs` accepts: channels and their order,
  sample format, rates, length limit, and every field of the JSON file beside the WAV.
- **Done when:** someone can make a room that loads from the page alone, and `docs/rooms.md` links to it.

## 3. Make the automatic checks cover everything

- **File:** `.github/workflows/rust_ci.yml`
- **Goal:** the workflow runs `cargo test` for the plug-in package only, so the crates and the Linux
  app are not tested. Its `cargo build -p xtask` step cannot work, because `xtask` is not part of the
  workspace. It also runs `cargo update`, which ignores the lock file.
- **Done when:** a pull request run is green, uses `--locked`, runs `cargo test --workspace` and
  builds `xtask` with `--manifest-path xtask/Cargo.toml`.

## 4. Check licences automatically

- **File:** `.github/workflows/rust_ci.yml`
- **Goal:** run the three cargo-deny commands in [LICENSES.md](../LICENSES.md#checking-licences).
- **Done when:** a pull request that adds a dependency with a licence outside `deny.toml` fails.

## 5. A release archive that carries its notices

- **File:** new, `tools/package.py`, using `tools/notices.py`
- **Goal:** one command builds the plug-in in release mode and packs it as `.clap` with every file
  of `target/notices/plugin/`.
- **Done when:** the archive unpacks to the plug-in and its notices, and nothing from the builder's
  computer is inside apart from those.

## 6. A bug report form that fits an audio program

- **File:** `.github/ISSUE_TEMPLATE/bug_report.md`
- **Goal:** it asks for a browser and a smartphone's iOS version. Ask instead for the program, the
  commit, the system, the DAW or audio server, the headphones, and the room or SOFA file.
- **Done when:** every question helps reproduce a sound problem.

## 7. Make the Android app translatable, with French

- **File:** `apps/headstage-android/app/src/main/kotlin/org/openheadstage/app/MainActivity.kt` and
  `res/values/strings.xml`
- **Goal:** move the English text written in the code into string resources, then add
  `res/values-fr-rCA/strings.xml`.
- **Done when:** a phone set to Canadian French shows the screen in French, and in English otherwise.

## 8. An icon

- **File:** new, `packaging/linux/open-headstage.svg`, and `packaging/linux/open-headstage.desktop`
- **Goal:** an original icon, licensed for redistribution, in place of the generic headphone icon.
  No other company's marks or product shapes.
- **Done when:** it reads at 32 pixels, the desktop entry uses it, and the install steps copy it.

## 9. Try the build on a clean Debian or Ubuntu

- **File:** `README.md`, section Hear it, and `docs/building.md`
- **Goal:** the package lists there have not been tried on a clean install.
- **Done when:** the commands work from a fresh system, with your distribution and version named in
  the pull request.

## 10. Build on macOS or Windows

- **File:** `build.rs` (it links the system's libmysofa)
- **Goal:** nobody has built the plug-in there.
- **Done when:** the steps are in `docs/building.md` and `cargo test` passes on that system, or an issue says
  exactly where it stops.

## 11. Sort the old issue drafts

- **File:** `github_issues/`
- **Goal:** these are drafts from the project's first plan. Check each against the code.
- **Done when:** finished ones are deleted, the others are opened as issues, and the folder is gone.
