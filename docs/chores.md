# Maintenance & Upkeep of Kirin

This document outlines some of the basic processes for routine maintenance of Kirin. A lot of this is common sense (updating dependencies), but downstream forks and slightly different processes can make this hard to keep track of.

## Downstream & Upstream Packages

Kirin depends on a handful of projects that are extremely important to its development, notably `zgui` (and its surrounding crates like `zgui-terminal` and `zgui-editor`) and `kuna`. Both of these projects are in a pre-release state and thus have had issues/missing features requiring downstream forks these projects to address this.

Kirin must regularly rebase its downstream forks to keep up with the development pace of zgui and kuna. Where possible, Kirin should also attempt to upstream changes to these projects in the event that it finds a bug that can be fixed in an unopinionated and clean way.

Kuna is particularly a problem child because:
- It's maintained entirely by agents with minimal human review, meaning it regularly gets upwards of 30 commits a day, and publishes releases roughly every day.
- It is in alpha and therefore breaks internal APIs that kirin depends on.
- It publishes changelogs in a relatively unstructured way, which makes it hard for someone reading to separate one-off decompiler improvements that kirin automatically gets from new features that kirin might want to adopt.

When updating kuna:
1. Read the changelogs for all releases between the current version and the latest release.
2. Identify which changes are relevant to kirin. The most important changes are ones that will require manual intervention to properly take advantage of (e.g. new features), or ones fixing serious problems or adding consequential features. Kuna changelogs have a lot of noise in them due to being autonomously maintained through hill-climbing, most of the changes are minor fixes that aren't relevant.
3. Perform the rebase using the instructions in kirin's downstream Kuna fork. The fork is structured in such a way to make this process as painless as possible.
4. (agents should not automatically perform this) Create a new release tag in the downstream kuna repo, then updating the dependency version in kirin.

The maintenance policy zgui is a little more relaxed, as it doesn't receive daily releases like Kuna. This means we care a little less about making larger (possibly breaking) changes to zgui's internals for Kirin's needs.

## General Dependency Management

The dependency management policy is fairly common-sense. Kirin should try and stay up-to-date on its direct dependencies and share versions where possible. Kirin sets a `global-min-publish-age` of 7 days to try to dodge simple supply-chain attacks. This isn't a hard rule, and may be bypassed in some cases if there's a good reason.

## Rust Toolchain Versions

Kirin does not care about maintaining an MSRV and instead tries to stay relatively up-to-date with a recent version of stable rustc. The Rust toolchain used to build Kirin is specified in rust-toolchain.toml and should be semi-regularly updated such that we build on a Rust toolchain released in the last 3-ish months. It is likely that updating the toolchain will add new clippy lints, so running checks probably isn't a bad idea when doing this.

## Publishing New Versions of Kirin

The process is roughly as follows:
1. Make sure CI passes on main.
2. Update the version used by kirin's internal packages.
3. Create a new tag with that version.

## GitHub Actions Workflows

Kirin's CI and release pipelines depend on some other actions (e.g., `@actions/checkout`, `@dtolnay/rust-toolchain`) which should be regularly kept up-to-date. The same goes for container operating system versions.