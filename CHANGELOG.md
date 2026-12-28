# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0](https://github.com/parkerholladay/butter-stacks/compare/v0.2.0...v0.3.0) - 2026-12-28

### Added

- *(cli)* add Butter Stacks logo to help and onboarding ([#117](https://github.com/parkerholladay/butter-stacks/pull/117))
- *(guide)* add offline hands-on stacking tutorial ([#116](https://github.com/parkerholladay/butter-stacks/pull/116))
- *(sync)* enable post-sync cleanup after conflict stops ([#115](https://github.com/parkerholladay/butter-stacks/pull/115))
- *(submit)* open tip PR in browser on submit ([#114](https://github.com/parkerholladay/butter-stacks/pull/114))
- *(cli)* add built-in command aliases ([#112](https://github.com/parkerholladay/butter-stacks/pull/112))
- *(help)* adapt command lists to terminal width ([#111](https://github.com/parkerholladay/butter-stacks/pull/111))
- *(completion)* add interactive shell selector ([#110](https://github.com/parkerholladay/butter-stacks/pull/110))
- *(create)* interactively prompt for branch name ([#109](https://github.com/parkerholladay/butter-stacks/pull/109))
- *(restack)* update tracking metadata to improve stack repair ([#108](https://github.com/parkerholladay/butter-stacks/pull/108))
- *(cli)* page long help, stack listings and branch info automatically ([#107](https://github.com/parkerholladay/butter-stacks/pull/107))
- *(absorb)* amend upstack changes with staged files ([#105](https://github.com/parkerholladay/butter-stacks/pull/105))
- *(delete)* remove a layer and restack its children ([#104](https://github.com/parkerholladay/butter-stacks/pull/104))
- *(cli)* handle `Esc` and `Ctrl+C` consistently on interactive commands ([#102](https://github.com/parkerholladay/butter-stacks/pull/102))

### Fixed

- *(sync)* clean up whole stack when all has merged ([#106](https://github.com/parkerholladay/butter-stacks/pull/106))
- *(help)* fix `help` command and docs ([#103](https://github.com/parkerholladay/butter-stacks/pull/103))

## [0.2.0](https://github.com/parkerholladay/butter-stacks/compare/v0.1.0...v0.2.0) - 2026-12-22

### Added

- *(submit)* optimize pre-push checks ([#99](https://github.com/parkerholladay/butter-stacks/pull/99))
- *(submit)* optimize post-push nav comment updates ([#98](https://github.com/parkerholladay/butter-stacks/pull/98))
- *(submit)* announce pre-check and post-push activity ([#97](https://github.com/parkerholladay/butter-stacks/pull/97))
- *(cli)* add support for `--no-verify` in commands ([#96](https://github.com/parkerholladay/butter-stacks/pull/96))
- *(cli)* add trunk shortcut to switch ([#87](https://github.com/parkerholladay/butter-stacks/pull/87))
- *(cli)* add rename command ([#86](https://github.com/parkerholladay/butter-stacks/pull/86))
- *(cli)* add pop command ([#85](https://github.com/parkerholladay/butter-stacks/pull/85))
- *(cli)* add branch information commands ([#84](https://github.com/parkerholladay/butter-stacks/pull/84))
- *(cli)* show restack hints in ls and switch ([#83](https://github.com/parkerholladay/butter-stacks/pull/83))
- *(cli)* add fold and squash commands ([#82](https://github.com/parkerholladay/butter-stacks/pull/82))
- *(submit)* track remote branches and cache pull request details ([#81](https://github.com/parkerholladay/butter-stacks/pull/81))
- *(cli)* support Linux ARM64 release builds ([#44](https://github.com/parkerholladay/butter-stacks/pull/44))
- *(cli)* offer to delete merged local branches after `bs sync` ([#42](https://github.com/parkerholladay/butter-stacks/pull/42))
- *(cli)* add `uninstall` command ([#40](https://github.com/parkerholladay/butter-stacks/pull/40))
- *(cli)* add `upgrade` command ([#39](https://github.com/parkerholladay/butter-stacks/pull/39))
- create install scripts for `bs` ([#38](https://github.com/parkerholladay/butter-stacks/pull/38))
- *(cli)* add `move` command ([#36](https://github.com/parkerholladay/butter-stacks/pull/36))
- *(cli)* add `reorder` command ([#32](https://github.com/parkerholladay/butter-stacks/pull/32))
- *(cli)* add `modify` command ([#31](https://github.com/parkerholladay/butter-stacks/pull/31))
- *(cli)* add `switch` to interactively navigate stacks ([#30](https://github.com/parkerholladay/butter-stacks/pull/30))
- *(cli)* add color to command outputs ([#29](https://github.com/parkerholladay/butter-stacks/pull/29))
- *(cli)* support a set of global CLI options ([#28](https://github.com/parkerholladay/butter-stacks/pull/28))
- *(cli)* add `-l` arg alias for `ls --long` ([#27](https://github.com/parkerholladay/butter-stacks/pull/27))
- *(cli)* support clustered short args for `create` ([#26](https://github.com/parkerholladay/butter-stacks/pull/26))
- *(cli)* add `--dry-run` to all major write commands ([#24](https://github.com/parkerholladay/butter-stacks/pull/24))
- *(cli)* add `untrack` for local branches ([#20](https://github.com/parkerholladay/butter-stacks/pull/20))

### Fixed

- *(track)* sort parent candidates in `track` interactive ([#79](https://github.com/parkerholladay/butter-stacks/pull/79))
- *(create)* keep HEAD attached while committing ([#76](https://github.com/parkerholladay/butter-stacks/pull/76))
- *(test)* isolate executable fixture writers to prevent ETXTBSY ([#46](https://github.com/parkerholladay/butter-stacks/pull/46))
- *(cli)* clarify sync and restack failures on narrow terminals ([#43](https://github.com/parkerholladay/butter-stacks/pull/43))
- *(cli)* sync failure to handle merged stack ([#41](https://github.com/parkerholladay/butter-stacks/pull/41))
- *(cli)* use same menu marker in `create`/`modify` as `switch` ([#37](https://github.com/parkerholladay/butter-stacks/pull/37))
- *(cli)* `sync` updates both trunk and its remote ref ([#35](https://github.com/parkerholladay/butter-stacks/pull/35))
- *(cli)* sort PRs in comment the same as `ls` ([#23](https://github.com/parkerholladay/butter-stacks/pull/23))
- *(cli)* trim verbose output of `submit` ([#22](https://github.com/parkerholladay/butter-stacks/pull/22))
- *(cli)* format broken meta in `ls` for clarity ([#21](https://github.com/parkerholladay/butter-stacks/pull/21))
- *(release)* race condition in publish would fail the job ([#19](https://github.com/parkerholladay/butter-stacks/pull/19))

### Other

- check help content directly while retaining CLI dispatch coverage ([#95](https://github.com/parkerholladay/butter-stacks/pull/95))
- track shared fixture chains in one pass ([#94](https://github.com/parkerholladay/butter-stacks/pull/94))
- avoid redundant creates in branch setup ([#93](https://github.com/parkerholladay/butter-stacks/pull/93))
- simplify branch setup in submit fixtures ([#92](https://github.com/parkerholladay/butter-stacks/pull/92))
- batch tracking in modify fixtures ([#91](https://github.com/parkerholladay/butter-stacks/pull/91))
- simplify branch setup in restack fixtures ([#90](https://github.com/parkerholladay/butter-stacks/pull/90))
- simplify sync fixtures for transport and tracking checks ([#89](https://github.com/parkerholladay/butter-stacks/pull/89))
- speed up CLI fixtures and strengthen coverage ([#88](https://github.com/parkerholladay/butter-stacks/pull/88))
- reorder `ls` and `switch` lane colors ([#80](https://github.com/parkerholladay/butter-stacks/pull/80))
- *(help)* retain representative offline dispatch workflows ([#75](https://github.com/parkerholladay/butter-stacks/pull/75))
- *(cli)* cover help routing and completion choices ([#74](https://github.com/parkerholladay/butter-stacks/pull/74))
- *(restack)* isolate replay boundary decisions ([#73](https://github.com/parkerholladay/butter-stacks/pull/73))
- *(restack)* cover recovery scope markers and selection ([#72](https://github.com/parkerholladay/butter-stacks/pull/72))
- *(restack)* separate parent and cutoff updates from replay ([#71](https://github.com/parkerholladay/butter-stacks/pull/71))
- *(move)* isolate destination eligibility ([#70](https://github.com/parkerholladay/butter-stacks/pull/70))
- *(cli)* focus argument rejection checks on command boundaries ([#69](https://github.com/parkerholladay/butter-stacks/pull/69))
- *(submit)* focus rejection workflows on publication safety ([#68](https://github.com/parkerholladay/butter-stacks/pull/68))
- *(sync)* keep workflow checks separate from evidence permutations ([#67](https://github.com/parkerholladay/butter-stacks/pull/67))
- *(sync)* isolate local deletion confirmation ([#66](https://github.com/parkerholladay/butter-stacks/pull/66))
- *(submit)* isolate navigation comment selection ([#65](https://github.com/parkerholladay/butter-stacks/pull/65))
- *(submit)* separate pull request selection from API reads ([#64](https://github.com/parkerholladay/butter-stacks/pull/64))
- *(stack)* separate missing branch classification from Git inventory ([#63](https://github.com/parkerholladay/butter-stacks/pull/63))
- *(sync)* isolate squash evidence validation ([#62](https://github.com/parkerholladay/butter-stacks/pull/62))
- *(submit)* cover navigation rendering and publication status ([#61](https://github.com/parkerholladay/butter-stacks/pull/61))
- *(reorder)* expand editor input coverage ([#60](https://github.com/parkerholladay/butter-stacks/pull/60))
- *(restack)* cover move and replay arguments ([#59](https://github.com/parkerholladay/butter-stacks/pull/59))
- *(track)* cover tracking and untracking arguments ([#58](https://github.com/parkerholladay/butter-stacks/pull/58))
- *(create)* cover argument parsing and flag combinations ([#57](https://github.com/parkerholladay/butter-stacks/pull/57))
- *(cli)* cover global option normalization ([#56](https://github.com/parkerholladay/butter-stacks/pull/56))
- *(list)* cover graph layout and missing branches ([#55](https://github.com/parkerholladay/butter-stacks/pull/55))
- *(nav)* cover stack target selection and ambiguity ([#54](https://github.com/parkerholladay/butter-stacks/pull/54))
- *(stack)* cover metadata validation and graph traversal ([#53](https://github.com/parkerholladay/butter-stacks/pull/53))
- *(test)* document shared harness and fixture conventions ([#52](https://github.com/parkerholladay/butter-stacks/pull/52))
- *(test)* replace Python gh fixture with compiled Rust stub ([#51](https://github.com/parkerholladay/butter-stacks/pull/51))
- *(test)* move redundant submit and sync permutations into unit tests ([#50](https://github.com/parkerholladay/butter-stacks/pull/50))
- *(test)* build stack fixtures with native Git and bs track ([#49](https://github.com/parkerholladay/butter-stacks/pull/49))
- *(test)* consolidate shared CLI harness and fixture helpers ([#48](https://github.com/parkerholladay/butter-stacks/pull/48))
- *(test)* standardize executable fixtures and shell setup ([#47](https://github.com/parkerholladay/butter-stacks/pull/47))
- *(create)* avoid redundant stack validation ([#45](https://github.com/parkerholladay/butter-stacks/pull/45))
- add `AGENTS.md` to provide consistent context ([#25](https://github.com/parkerholladay/butter-stacks/pull/25))
- fix PRs to all run CI ([#34](https://github.com/parkerholladay/butter-stacks/pull/34))

## [0.1.0](https://github.com/parkerholladay/butter-stacks/releases/tag/v0.1.0) - 2026-12-15

### Added

- *(cli)* Add `help --all` and full CLI reference
- *(cli)* add shell completion
- *(cli)* enable stacking off child stack branches
- *(cli)* submit stacked PRs
- *(cli)* update stacks from trunk with `sync`
- *(cli)* `restack` local branches with `continue` and `abort` support
- *(cli)* support tracking repair after git history rewrites
- *(cli)* add `--long ` arg to `ls`
- *(cli)* enable navigation from trunk
- *(cli)* rename to `butter-stacks` with `bs` exe
- *(cli)* create tracked stack branches with `create`
- *(cli)* add stack navigation
- *(cli)* list tracked stacks with `ls` ([#4](https://github.com/parkerholladay/butter-stacks/pull/4))
- *(cli)* adopt existing local stack with `track` ([#3](https://github.com/parkerholladay/butter-stacks/pull/3))
- *(cli)* implement interactive `init` command ([#2](https://github.com/parkerholladay/butter-stacks/pull/2))
- *(cli)* bootstrap the Butter CLI

### Other

- automate binary releases ([#1](https://github.com/parkerholladay/butter-stacks/pull/1))
- add MPL 2.0 licnese
- Add commit lint and rust check github workflow
- add setup instructions and pre-commit hook
