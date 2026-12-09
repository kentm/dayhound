# Repository Guidelines

## Project Structure

The Dayhound workspace has no source, test, or asset directories yet. Keep
implementation files, tests, and static assets easy to find as the project takes
shape. When adding the first project files, document the actual directory layout
and point contributors to the main entry point in the root `README.md`.

## Build and Local Development

The workspace has no build or run commands yet. When introducing tooling, document
the prerequisites and exact commands to install dependencies, build, run locally,
and execute checks from the repository root. Include any required local setup and
verify that the commands work from a fresh checkout.

## Coding Style and Testing

Follow the conventions in nearby code for indentation, naming, and file
organization. If a change introduces a language or toolchain, document its
formatter and linter commands alongside the build instructions. Name tests for
the behavior they verify and use the test runner's file naming conventions. Add
regression coverage for bug fixes once a test runner is available. Document how
to run the full suite and an individual test when introducing the runner.

## Commits and Pull Requests

Write short, imperative commit subjects such as `Document local setup`. Keep each
commit focused on one change. In pull requests, explain what changed and why,
list the checks you ran and their results, and link any related issue. Include
screenshots or a short recording when changing the user interface.
