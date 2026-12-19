---
name: obsidian-update-graph
description: Maintain an Obsidian-compatible update.md changelog hub and linked knowledge-graph notes under docs/obsidian-graph/ after every completed feature, milestone, refactor, or bug fix.
---

# Obsidian Update Graph (`obsidian-update-graph`)

Maintain a clean, Hub-and-Spoke Obsidian changelog and module knowledge graph at the repository root (`update.md`) and under `docs/obsidian-graph/` so changes branch cleanly in Obsidian Graph View.

## 1. Trigger & Scope

- **Run automatically** at the end of every completed milestone, feature, bug fix, or notable refactor **after** verification/tests pass.
- **Skip** for trivial read-only Q&A, pure research turns, or unfinished drafts.

## 2. 3-Layer Obsidian Graph Architecture (Hub-and-Spoke)

1. **Root Hub (`update.md` at repo root)**
   - Frontmatter:
     ```yaml
     ---
     tags: [type/hub, project/changelog]
     updated: YYYY-MM-DD
     ---
     ```
   - Entries ordered **reverse-chronologically** (newest on top).
   - Each entry contains:
     - Date and wikilink to its update node: `[[YYYY-MM-DD-<slug>]]`
     - 3–5 concise bullets summarizing what changed
     - Verification status (exact check/test result observed, or what was skipped)
     - `[[wikilinks]]` to touched module nodes

2. **Update Nodes (`docs/obsidian-graph/updates/YYYY-MM-DD-<slug>.md`)**
   - Frontmatter:
     ```yaml
     ---
     tags: [type/update, status/done]
     date: YYYY-MM-DD
     scope: <feature-or-milestone>
     ---
     ```
   - Links back to `[[update]]`.
   - Summarizes key architectural decisions and behavioral changes.
   - Lists modified/created files as inline code (e.g., `` `crates/x1t-smooth/src/pipeline.rs` ``) — **never** create individual notes for minor source files.
   - Links out to affected module nodes (`[[x1t-smooth]]`, `[[x1t-blur]]`, etc.).

3. **Module / Subsystem Nodes (`docs/obsidian-graph/modules/<module-name>.md`)**
   - Frontmatter:
     ```yaml
     ---
     tags: [type/module, layer/backend] # or layer/frontend, layer/infra
     ---
     ```
   - Represents crates or major subsystems (e.g. `x1t-smooth`, `x1t-blur`, `x1t-fps`, `batch-queue`, `SmoothFrameTab`), **never** minor source files, to keep Obsidian Graph View readable.
   - Lists module responsibilities, dependencies/connections to other module nodes via `[[wikilinks]]` (creating multi-hop dependency branches), and an incremental changelog linking back to update nodes.

## 3. Strict Obsidian Graph Rules

- **Always use Obsidian `[[wikilinks]]`** (never relative Markdown file links like `[x](docs/...)` or `../modules/...`) for graph edges between `update.md`, update nodes, and module nodes.
- **Keep `update.md` concise and scannable**; put deeper architectural notes and full file lists inside the linked update node.
- **Update module nodes incrementally**; append new changelog bullets and new dependency links without overwriting prior history.

## 4. Execution Workflow

1. Inspect `git status --short` and recent verified changes to determine scope, touched modules, and verification status.
2. Create `docs/obsidian-graph/updates/YYYY-MM-DD-<slug>.md` linking to `[[update]]` and every touched module node.
3. For each touched crate or major subsystem, create or incrementally update `docs/obsidian-graph/modules/<module-name>.md` (responsibilities, `[[module]]` dependencies, and changelog link to `[[YYYY-MM-DD-<slug>]]`).
4. Prepend the concise summary entry to `update.md` and update `updated: YYYY-MM-DD` in its frontmatter.
