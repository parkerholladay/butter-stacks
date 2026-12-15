# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
