# Roadmap Format

`ROADMAP.md` is parsed by `scripts/update_roadmap.ps1`. Keep the structure below so the roadmap dashboard remains accurate.

## Status headings

A task heading starts at level 2 or deeper and puts exactly one status marker after the heading hashes:

```markdown
## ✅ 2. A planned task
### 📝 E1. A recorded subtask
### ✔️ Item 1. A completed subtask
```

Supported markers are:

| Marker | Status |
| --- | --- |
| `✅` | Agreed |
| `📝` | Recorded |
| `❓` | Needs a decision |
| `✔️` | Done |
| `❌` | Decided against |
| `❄️` | Parked |

Use `## ✔️ Done` only as the completed-items section heading. It is ignored as a task, but its level-3 status headings are parsed normally.

## Rejected and parked details

`Decided against` and `Parked` are section headings. Put each detail on its own Markdown bullet directly below the section heading:

```markdown
## ❌ Decided against

- **C4** — Do not add this feature.
- **D1** — Keep the current behavior.

## ❄️ Parked

- **Future feature** — Revisit when the supporting API is stable.
```

The updater emits each bullet as a level-3 dashboard row and inherits the section status. Wrapped lines belonging to a bullet are joined into the same detail. End these sections before the next level-2 heading; a `---` separator is safe.

## Other content

- Use ordinary level-2 headings for roadmap sections that should be recognized as tasks.
- Use level-3 or deeper status headings for individual items when each item needs its own status.
- Headings without a supported status marker are ignored by the updater.
- Keep explanatory prose below its task heading; it is not used to infer status.
- Keep status markers and headings in UTF-8.

## Update the dashboard

Run this from the repository root after changing `ROADMAP.md`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\update_roadmap.ps1
```

The generated file is `tasks/roadmap-dashboard.md`. Do not edit that generated file manually.
