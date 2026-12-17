# ICM Integrations

ICM integrates with **17 AI tools** across 4 integration modes: MCP server, CLI instructions, skills/rules, and hooks.

## Quick Setup

```bash
# Install everything for all detected tools
icm init --mode all

# Or pick a specific mode
icm init --mode mcp      # MCP server configs (default)
icm init --mode cli      # Inject instructions into CLAUDE.md, AGENTS.md, etc.
icm init --mode skill    # Slash commands & rules
icm init --mode hook     # Claude Code hooks + OpenCode plugin
```

## Supported Tools

### Editors & IDEs

#### Claude Code

```bash
# Option 1: MCP (recommended)
claude mcp add icm -- icm serve

# Option 2: Full setup (MCP + hooks + skills)
icm init --mode all
```

**Config:** `~/.claude.json` → `mcpServers.icm`

**Hooks (optional):**

| Hook | Event | What it does |
|------|-------|-------------|
| `icm hook pre` | PreToolUse | Auto-allow `icm` memory commands (`store`, `recall`, ...) |
| `icm hook post` | PostToolUse | Extract facts every 15 calls |
| `icm hook compact` | PreCompact | Extract before context compression; with `[extraction.conversation] enabled`, queue the conversation for LLM extraction |
| `icm hook prompt` | UserPromptSubmit | Inject recalled context; with `[extraction] each_prompt`, run the keyword pass over the agent's last turn in the background; with `[extraction.conversation] in_session`, queue full conversation excerpts for LLM extraction |

**Skills:** `/recall`, `/remember` slash commands.

---

#### Claude Desktop

```bash
icm init --mode mcp
```

**Config:** `~/Library/Application Support/Claude/claude_desktop_config.json` → `mcpServers.icm`

---

#### Cursor

```bash
icm init --mode mcp
icm init --mode skill   # Installs ~/.cursor/rules/icm.mdc
```

**MCP Config:** `~/.cursor/mcp.json` → `mcpServers.icm`

**Rule file:** `~/.cursor/rules/icm.mdc` — Always-on rule that instructs Cursor to use ICM for persistent memory.

---

#### Windsurf

```bash
icm init --mode mcp     # MCP server
icm init --mode cli     # Injects instructions into .windsurfrules
```

**MCP Config:** `~/.codeium/windsurf/mcp_config.json` → `mcpServers.icm`

**Rules:** `.windsurfrules` in project root — project-scoped instructions.

---

#### VS Code / GitHub Copilot

```bash
icm init --mode mcp     # MCP server for VS Code
icm init --mode cli     # Injects instructions into .github/copilot-instructions.md
```

**MCP Config:** `~/Library/Application Support/Code/User/mcp.json` → `servers.icm`

> Note: VS Code uses `"servers"` as the JSON key, not `"mcpServers"`.

**Copilot instructions:** `.github/copilot-instructions.md` — automatically loaded by GitHub Copilot at session start. Contains ICM recall/store instructions.

---

#### Zed

```bash
icm init --mode mcp
```

**Config:** `~/.zed/settings.json` → `context_servers.icm`

Zed uses a nested format:
```json
{
  "context_servers": {
    "icm": {
      "command": { "path": "/path/to/icm", "args": ["serve"] }
    }
  }
}
```

---

### Terminal Tools

#### Amp

```bash
icm init --mode mcp
icm init --mode skill   # Installs /icm-recall and /icm-remember
```

**Config:** `~/.config/amp/settings.json` → `amp.mcpServers.icm`

**Skills:** `~/.config/amp/skills/icm-recall.md`, `icm-remember.md`

---

#### Amazon Q

```bash
icm init --mode mcp
```

**Config:** `~/.aws/amazonq/mcp.json` → `mcpServers.icm`

---

#### OpenAI Codex CLI

```bash
icm init --mode mcp     # TOML config
icm init --mode cli     # Injects into AGENTS.md
icm init --mode hook    # SessionStart + PreToolUse + UserPromptSubmit
                        # (PostToolUse opt-in, see below)
```

**Config:** `~/.codex/config.toml`

```toml
[mcp_servers.icm]
command = "/path/to/icm"
args = ["serve"]
```

**Hooks:** `~/.codex/hooks.json` — the `hook` mode installs three hooks
by default: SessionStart, PreToolUse (auto-allow `icm` memory commands),
and UserPromptSubmit (recall injection).

**PostToolUse is opt-in** (issue #288): Codex fires PostToolUse on
every shell command, which generates ~14k events / 24h and floods
the store with tool-output bloat (paths, patch fragments, help
text, generic `note` entries). MCP + `AGENTS.md` alone are enough
for `icm_memory_store` to land curated facts via the model. If
you want PostToolUse extraction on Codex anyway, opt in with:

```bash
icm init --mode hook --with-codex-post-hook
```

…and tune `[extraction]` first (`extract_every`, `min_score`,
`store_raw = false`) so the auto-extracted memories stay useful.

**Instructions:** `AGENTS.md` in project root.

---

#### Gemini Code Assist

```bash
icm init --mode mcp
icm init --mode cli     # Injects into ~/.gemini/GEMINI.md
```

**Config:** `~/.gemini/settings.json` → `mcpServers.icm`

**Instructions:** `~/.gemini/GEMINI.md`

---

#### OpenCode

```bash
icm init --mode mcp     # MCP server config
icm init --mode hook    # Installs the TS plugin for your OpenCode version
```

**MCP Config:** `~/.config/opencode/opencode.json` → `mcp.icm`

**Plugin:** `~/.config/opencode/plugins/icm.ts`. OpenCode 2 does not run V1 plugins: `icm init` reads `opencode --version` and installs the V2 plugin (`plugins/opencode-icm-v2.ts`, `@opencode/plugin`) for OpenCode 2 and later, the V1 one (`plugins/opencode-icm.ts`) otherwise, and replaces ICM's own plugin when it is the other version's. After upgrading OpenCode to 2, run `icm init --mode hook` again.

| V1 hook | V2 hook | What it does |
|---------|---------|-------------|
| `tool.execute.after` | `ctx.tool.hook("execute.after")` | Queue tool output (and failed calls' errors) for extraction |
| `experimental.session.compacting` | `ctx.session.hook("compaction")` | Queue the assistant's last messages before compaction |
| `experimental.chat.system.transform` | `ctx.session.hook("context")` | Inject the wake-up pack and the project's memories (V2: on every model request, computed once per session) |

---

#### Mistral Vibe

```bash
icm init --mode mcp     # TOML config ([[mcp_servers]] array)
icm init --mode cli     # Injects into ~/.vibe/AGENTS.md
icm init --mode skill   # Installs /icm-recall, /icm-remember,
                        # /icm-remember-session skills
icm init --mode hook    # pre_tool + post_tool hooks
```

**Config:** `~/.vibe/config.toml` (or `$VIBE_HOME/config.toml`)

```toml
[[mcp_servers]]
name = "icm"
transport = "stdio"
command = "/path/to/icm"
args = ["serve"]
```

**Instructions:** `~/.vibe/AGENTS.md` — loaded into every Vibe session's
system prompt at startup.

**Skills:** `~/.vibe/skills/icm-{recall,remember,remember-session}/SKILL.md`
(`user-invocable: true`, so they surface as `/icm-*` slash commands).

**Hooks:** `~/.vibe/hooks.toml` (TOML, `[[hooks]]` array of tables):

| Hook | Event | What it does |
|------|-------|-------------|
| `icm hook pre` | `pre_tool` (matcher `bash`) | Auto-allow `icm` memory commands (`store`, `recall`, ...) |
| `icm hook post` | `post_tool` (all tools) | Extract facts from tool output |

Vibe's hook system only offers `pre_tool`, `post_tool` and `post_agent`
lifecycle events — there is no SessionStart / UserPromptSubmit /
PreCompact equivalent, so no wake-up pack or prompt-recall hook exists
for Vibe. Recall at session start is covered by the `~/.vibe/AGENTS.md`
instructions from `cli` mode instead.

---

### VS Code Extensions

#### Cline

```bash
icm init --mode mcp
```

**Config:** `~/Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json`

---

#### Roo Code

```bash
icm init --mode mcp
icm init --mode skill   # Installs ~/.roo/rules/icm.md
```

**Config:** `~/Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json`

**Rule:** `~/.roo/rules/icm.md`

---

#### Kilo Code

```bash
icm init --mode mcp
```

**Config:** `~/Library/Application Support/Code/User/globalStorage/kilocode.kilo-code/settings/mcp_settings.json`

---

## Integration Modes Summary

| Mode | What it does | Tools |
|------|-------------|-------|
| `mcp` | Configures MCP server in each tool's config | All 15 tools |
| `cli` | Injects ICM instructions into instruction files | Claude Code, Codex, Gemini, Copilot, Windsurf, Mistral Vibe |
| `skill` | Creates slash commands and rule files | Claude Code, Cursor, Roo Code, Amp, Mistral Vibe |
| `hook` | Installs hooks/plugins for automatic extraction | Claude Code (5 hooks), Gemini CLI (5 hooks), Codex CLI (3 hooks; PostToolUse opt-in, #288), Copilot CLI (4 hooks), OpenCode (TS plugin), Mistral Vibe (2 hooks) |

## Manual Setup

For any MCP-compatible tool not listed above:

```json
{
  "command": "icm",
  "args": ["serve"],
  "env": {}
}
```

Or with compact mode (shorter responses, fewer tokens):

```json
{
  "command": "icm",
  "args": ["serve", "--compact"],
  "env": {}
}
```

## MCP Tools Available

When connected via MCP, these 18 tools are available:

| Tool | Description |
|------|-------------|
| `icm_memory_store` | Store a memory |
| `icm_memory_recall` | Search memories (hybrid: FTS + vector) |
| `icm_memory_update` | Update an existing memory |
| `icm_memory_forget` | Delete a memory |
| `icm_memory_consolidate` | Merge topic memories into one |
| `icm_memory_health` | Topic hygiene audit |
| `icm_memory_embed_all` | Generate embeddings for all memories |
| `icm_memory_extract_patterns` | Detect recurring patterns |
| `icm_memory_list_topics` | List all topics with stats |
| `icm_memory_stats` | Global statistics |
| `icm_memoir_create` | Create a knowledge graph |
| `icm_memoir_show` | Display memoir structure |
| `icm_memoir_add_concept` | Add concept to memoir |
| `icm_memoir_link` | Link concepts |
| `icm_memoir_search` | Search within a memoir |
| `icm_memoir_search_all` | Search across all memoirs |
| `icm_feedback_record` | Record a correction |
| `icm_feedback_search` | Search past corrections |
