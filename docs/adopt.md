# Set this up for every agent and in CI

Instructions get an agent started. The CI step is what stops a bad README.

## 1. Install the two programs

```sh
cargo install --path .
```

This puts `readme` on your PATH. Badges also need a `shieldcn` binary, built from
[shieldcn-zig](https://github.com/MChorfa/shieldcn-zig). Put it on PATH or set `SHIELDCN` to its location.
To go without badges, remove `badges` from `readme.yaml`.

## 2. Tell the agents

Paste [the rule block](../agents/AGENTS.block.md) into the root `AGENTS.md`.
Codex, Cursor and Copilot read that file.
Claude Code 2.1.277 and later reads it when there is no `CLAUDE.md`, except on Bedrock, Vertex and Foundry.
If you have a `CLAUDE.md`, or use one of those, put the line `@AGENTS.md` in `CLAUDE.md`.

The rule block says what to do. [The skill](../skills/readme-contract/SKILL.md) teaches how to do it well:
which output proves a statement, how to count tests, and why a command fails only inside `readme run`.
An agent reads it when it meets a `readme.yaml`. Copy it to where your agent looks for skills:

```sh
mkdir -p ~/.agents/skills && cp -R skills/readme-contract ~/.agents/skills/
```

Claude Code looks in `~/.claude/skills`, or in `.claude/skills` for one repository.

## 3. Give Claude Code the result of each edit

Merge [this hook](../agents/claude-settings.json) into `.claude/settings.json`.
After each edit it runs `readme check` and shows Claude what failed.
It cannot undo the edit, so CI still has to check.

## 4. Fail the build

```sh
readme run && git add -N . && git diff --exit-code
```

`readme run` exits 1 when a command fails. `git diff` fails when the committed README is not the one just produced.
Use the same shieldcn build everywhere, or the badge files will differ.

## Move an existing README

1. Run `readme audit README.md` and read what it finds.
2. Run `readme init` with the closest kind, and fill it from the code, not from the old README.
3. Move reference tables to `docs/`.
4. Run `readme run`. Fix the code or drop the statement for each failure.
