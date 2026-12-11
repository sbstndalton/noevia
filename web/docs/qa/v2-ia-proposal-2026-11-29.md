# v2 information architecture for a novice: proposal, 2026-11-29

Branch `v2-novice`. Proposal only, no code, no visual redesign. Method from the `noevia-ui-review` skill: this screen is for a non-expert who wants to start using Noevia; one lens per pass (hierarchy, copy, first-run); every claim checked against the code. Companion: `v2-placeholder-audit-2026-11-29.md` (row ids such as AG18 refer to it).

Rules used: one home per function; no duplicate entry points, labels or counters; plain names; a "what do I do first" path; advanced and admin parts behind progressive disclosure; mobile first (bottom tabs, one drawer); unfinished features hidden, not labelled "Sample".

## BEFORE: where each function is reachable today

```
Rail (desktop; Rail.tsx)                          Mobile (AppShell.tsx)
 header: Search chats (404)                        bottom tabs (24, ~125-149): Chat Agents Projects Diary More
 QUICK  New chat (74)        -> #/chat             More drawer (167-176): Engine, Settings, Account row
        Scheduled (75)       -> #/agents/tasks     hamburger on every page (SurfaceLayout.tsx:45) opens
        Daily brief (76)     -> #/agents/feed        the same Quick + Surfaces + Projects + chats (161)
 SURFACES Chat Agents[badge 104] Projects(95) Diary Engine[dot 105]
 PROJECTS heading (134) + "+" (138) + rows (143, all open the library)
 RECENTS  All, "only active" filter (280), search (295), Archived (317)
 footer   account menu {Settings 375, Classic Noevia 376, Sign out 378} + gear Settings (381)
Top bar, every page (SurfaceLayout.tsx:42-66): title, actions, [Engine pill][Remote Browser pill] (QuickToggles 50/51), inspector icon
Chat       composer: [+] {Add files x, Project context x, From the vault x, Tools->Access, Connectors->Access} [Web] [Model picker]
           [Chat|Agent] (Chat.tsx:38)  suggestions (294)
Agents     header Mode menu {Briefing, Stream, Console} (1463); tabs Feed|Tasks|Outputs|Access (1826-1829)
             (Stream and Console hide the tabs behind a "..." menu, 1778)
           Feed: Run brief / Pause / Stop all (729), away summary, channels, Needs you, Updates, composer
           Tasks: Live code tasks, "Agent runs" + the same Run brief / Pause / Stop all (1007), Scheduled routines (1092)
           Access: real tools, sample rules, subscriptions, connectors; inspector: Run tree | Remote browser | Output
Projects   Library -> project: Home | Vault; inspector "Links and inbox"
Diary      calendar popover + inspector "Memory and storage" (Browse months)
Engine     tabs Models | Downloads | Auto-tune | Machines | Usage; inspector "Model card"
Settings   dialog (SettingsDialog.tsx:22): Appearance, Layout, Account, Integrations, Privacy, Engine
Members / admin users: not in v2 (classic only, SettingsView.tsx:237)
```

Repeats (same thing, several doors):

| function | places | file:line |
|---|---|---|
| New chat | "New chat" row, "Chat" row, Chat tab, shortcut | `Rail.tsx:74,98`, `AppShell.tsx:24,70` |
| Agents | rail row, mobile tab, Chat "Agent" segment, Scheduled, Daily brief | `Rail.tsx:75,76,98`, `Chat.tsx:42` |
| Scheduled work (3 names, 1 page) | "Scheduled", tab "Tasks", "Scheduled routines" | `Rail.tsx:75`, `Agents.tsx:1827,1095` |
| Daily brief | rail shortcut, Feed "Run brief now", Tasks "Run brief now" | `Rail.tsx:76`, `Agents.tsx:729,1007` |
| "Needs you" counter (5, two sources) | rail badge, header, Feed tab, Feed heading, Task count | `Rail.tsx:104`, `Agents.tsx:1728,1826,743,1018` |
| Tools and connectors | two Composer items to one page, Access tab, Settings > Integrations | `Composer.tsx:79,81`, `SettingsPanes.tsx:176` |
| Engine / models | rail row, top pill, rail dot, mobile More, picker link, Settings > Engine | `Rail.tsx:98,105`, `QuickToggles.tsx:50`, `AppShell.tsx:170`, `ModelPicker.tsx:108` |
| Model and effort | composer picker, Settings > Engine "Default effort", Machines selects | `ModelPicker.tsx:99`, `SettingsPanes.tsx:287`, `Engine.tsx:219` |
| Remote browser (unbuilt) | pill, Feed button, inspector tab, Access card | `QuickToggles.tsx:51`, `Agents.tsx:484,1332`, `mock.ts:373` |
| Settings | gear, menu item, mobile More, shortcut | `Rail.tsx:375,381`, `AppShell.tsx:173,67` |
| Sign out / classic link | menu and pane; menu, sign-in, 5 pane links | `Rail.tsx:376,378`, `SettingsPanes.tsx:171` |
| Projects | rail heading, "Projects" surface row, "+", library button | `Rail.tsx:95,134,138`, `Projects.tsx:94` |
| Agent layout | Agents header menu and Settings > Layout (plus a Chat\|Agent setting) | `Agents.tsx:1463`, `SettingsDialog.tsx:338,401` |
| Diary switches | Account > Diary, Privacy > Mirror to Diary, Integrations > Storage | `SettingsPanes.tsx:145,246,185` |
| Right panel | one icon, four meanings (Run, Memory and storage, Links and inbox, Model card) | `SurfaceLayout.tsx:54-64` |
| "Unreal" labels | PreviewNote banner, `Sample` badge, `Preview` badge, `Live` badge | `PreviewNote.tsx`, `Agents.tsx:422,1011,1198` |

## AFTER: one home per function

```
Desktop rail                                   Mobile (bottom tabs, 4 or 5)
 Noevia                    [search]             Chat | Projects | Agents* | Diary* | Me
 + New chat                (the only one)       Chat tab = new-chat screen; history in a drawer
 Projects  (expands to the project list;         that holds chats only (search, pinned, archived in ...)
            a row opens THAT project)           Me = Settings, Models*, Sign out
 Agents*   (badge = the one Needs you count)
 Diary*
 Models**  (admin only; was "Engine")
 Chats     Pinned, Recent, [...] Archived
 footer    avatar menu: Settings, Sign out       (* only when it works: Agents answers /api/agents,
                                                   Diary when diaryEnabled;  ** admins only)
Top bar: title and this page's own actions. No Engine pill, no Remote Browser pill.
         A "Model offline" notice appears only when the engine is down.
Chat       composer: [+] {Add files, Tools and connections} [Web] [Model picker]; no Chat|Agent switch
Projects   list -> project: Chats, Files and notes, Instructions and memory (editable)
Agents*    Today (brief, Needs you, updates) | Activity (runs, with Cancel and Archive) ; one "..." menu: Run brief now, Pause, Stop all
Diary*     Write today | Look back (real months and days)
Models**   Installed | Add a model | Computers | Tuning (Advanced) | Defaults (routing, thinking, sampling)
Settings   You (profile, sending, notifications, devices, passkeys, Diary on/off, Usage)
           Look (mode and theme; "Advanced look" collapsed: fonts, colours, layout)
           Privacy and data | Connections (storage, ChatGPT, providers, connectors) | People** (members, invitations, recovery)
           Advanced: "Show unfinished features" (off by default; a Preview label lives here only)
```

Function to home:

| function | one home |
|---|---|
| Chat | Chat tab; New chat button; chat list |
| Projects (files, notes, instructions) | Projects |
| Diary | Diary (hidden when off) |
| Agents (brief, approvals, runs) | Agents (hidden until the backend answers) |
| Models, downloads, tuning, computers | Models (admins) |
| Model choice for one chat or project | the composer picker only |
| Usage | Settings > You |
| Members | Settings > People (admins; today classic only) |
| Tools and connectors | Settings > Connections; composer shows only "Tools and connections" |
| Appearance and layout | Settings > Look |

## What moves, merges, goes (and why)

| change | what | reason |
|---|---|---|
| MERGE | "New chat" + "Chat" row + Chat tab into one New chat | three doors to one action |
| MERGE | Scheduled + Tasks + Scheduled routines into Agents > Activity | one page, three names |
| MERGE | Daily brief rail shortcut + Feed + Run brief now (x2) into Agents > Today, one "..." menu | same action in three places |
| MERGE | the 5 Needs-you counters into one number from one source (backend summary when ON, code tasks otherwise) | five counters, two sources, disagree |
| MERGE | Composer Tools + Connectors, Access tab, Settings > Integrations into Settings > Connections | one place to manage, one place to use |
| MERGE | 4 Settings entries into one avatar menu; Rail gear removed | |
| MERGE | Projects heading, row and "+" into one Projects item; rows open the project (audit S4) | rows currently open the library |
| MERGE | Model and effort: picker for a chat/project, Models > Defaults for the account | three places set the same thing |
| MOVE | Engine becomes "Models", admins only; Usage moves to Settings > You | members never need machines; "Engine" is jargon |
| MOVE | Settings > Engine pane (routing, thinking, sampling, MTP) into Models > Defaults | it is a model setting |
| MOVE | Machines to Models > Computers; Auto-tune to Models > Tuning (Advanced) | progressive disclosure |
| MOVE | Members/invitations to Settings > People (admin) | not in v2 today |
| MOVE | Diary on/off and Mirror to Diary into one Settings > You > Diary group | two switches, two panes |
| MOVE | Look knobs (fonts, colours, rail order, pills, suggestions, mode switch) behind "Advanced look" | 12+ choices on the first Settings page |
| REMOVE | Chat \| Agent segment (CH2); Project context (CH4) and From the vault (CH5) menu items | not a mode; duplicate; unbuilt |
| REMOVE | Engine pill (show only as a "Model offline" notice); Remote Browser pill, Feed button, inspector tab, Access card (S1, AG5, AG14, AG18) | one unbuilt feature in four places |
| REMOVE | Agents composer, harness chooser, fake run, approval chip, Agent mode menu (AG6, AG8, AG9, AG10, AG22) | looks real, is fake |
| REMOVE | Scheduled routines and fake agents; Outputs tab; sample access rules, subscriptions, suggested connectors, MCP URL (AG12, AG17 to AG21) | B2: hide until the backend exists |
| REMOVE | Projects > Vault tab and Inbox (PR1, PR2) | B2 |
| REMOVE | Diary page until it saves (DI1 to DI3), with a link to the classic Diary | data-loss trap |
| REMOVE | Mobile history drawer's duplicate surface list; Reduce motion dead switch; chat-home sample suggestions | duplicates and fakes |

All "REMOVE" items return behind Settings > Advanced > "Show unfinished features", labelled Preview, so work is not lost and the owner can still demo it.

## First run: what do I do first?

Chat home replaces the three invented suggestions with a short card, shown until dismissed (preference per account):

1. **Ask your first question** (focuses the composer; three generic starters such as "Explain something simply", "Help me write a message", "Plan my week").
2. **Make a project for something you work on** (opens New project).
3. **Write in your diary** (shown only when Diary is on and working).
4. Admins only: **Add a model** (when Models is empty; opens Models > Add a model) and **Invite someone** (Settings > People).

Empty states say the next step in one line plus one button: Projects "Make your first project", Models "Add your first model", Agents (when on) "Nothing yet. Run your first brief", Diary "Write today's entry". No sample data anywhere outside the Advanced switch.

## Open questions for the owner

1. **Models for members.** Should people who are not administrators see no Models page at all (my recommendation), or a read-only list of what the app can use?
2. **Unfinished features.** OK to hide Agents, Diary, Vault, Outputs and the remote browser until they work, with one Advanced switch to see them? Or do you want some of them visible to you now, labelled Preview?
3. **Three Agents layouts.** Briefing, Stream and Console triple the work on screens that are not real yet. Keep only Briefing (renamed Today) until the real data is in?
