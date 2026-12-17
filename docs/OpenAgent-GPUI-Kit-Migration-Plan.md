# OpenAgent desktop frontend ni Rust ki marchadam

OpenAgent desktop frontend poorthiga Rust lo nadavali. Ippudu, future lo pani chese agents andaroo repo lo unna Rust frontend skills lo cheppina coding patterns maatrame vaadali.

## Ee migration lo cheyyalsinavi

- React, TypeScript, Tauri v2, WebView2, Astryx, Tailwind CSS ni desktop frontend nunchi teesesi, **GPUI Kit tho anni screens ni native Rust lo poorthiga redesign cheyyali.** Paatha layout ni alage unchalsina avasaram ledu.

- UI kosam `.agents/skills/gpui-kit-design-guides/references/design-guides.md` mundu chadavali. Code kosam `.agents/skills/gpui-kit/references/coding-guides.md` mariyu paniki sambandhinchina Rust skills follow avvali. Sontha coding style leda vere UI library patterns kalapakudadhu.

- **Fresh start.** Modati launch lo GPUI Kit default theme, providerla asalu perlu chupinchali. WebView2 nunchi theme, custom names import cheyyakudadhu. Paatha data delete cheyyalsina avasaram ledu.

- **Saved credentials.** `apps/desktop/src-tauri/src/keychain.rs` lo unna `dev.openagent.desktop` service, provider account keys alage unchali. Mundu save chesina credentials tho provider panichestundo verify cheyyali.

## Oke sari switch cheyyadaniki mundu

- **Windows first.** Windows lo actual native app ni authenticated sidecar tho run chesi anni features verify cheyyali. macOS, Linux runtime verification ni aa platforms ki support release chese mundu cheyyali.

- **Anni features verify ayye varaku existing desktop app default ga undali.** Native app lo chat, plugins, providers, settings anni panichestunnayani verify chesaka okesari switch cheyyali. Edaina required check fail ayina, run cheyyalekapoyina switch aapali.

- `apps/desktop/README.md` lo unna flows ni actual GPUI Kit app lo authenticated sidecar tho test cheyyali. Chat/Agent modes, streaming cancellation, model search, provider connect/disconnect, key rotation, recovery, keyboard navigation, wide/narrow windows, restart tarvatha kottha theme persistence cover cheyyali. Plugins saha prathi feature ki tests, runtime results ni `docs/architecture-coverage.md` lo record cheyyali.

## Desktop app ela panichestundi

- **Cross-platform architecture.** Windows-specific code ni UI, feature logic nunchi separate ga unchali. Existing `SecretStore`, `ExternalUrlOpener` interfaces dwaara keychain, browser operations ni isolate cheyochu.

- **Rust desktop, existing Bun backend.** `apps/sidecar` (Bun), `packages/ai` (TypeScript AI SDK) alage untayi. Native Rust app existing supervisor tho sidecar ni start chesi authenticated local HTTP/SSE dwaara connect avutundi. Tauri IPC teesesi Rust lone vault, safe URL opener ni vaadali. Sidecar restart, app close ayinappudu sidecar mariyu vault shutdown verify cheyyali.

- Udaharanaki, chat lo message pampithe GPUI Kit app authenticated request ni local sidecar ki pampistundi. Sidecar AI SDK ni pilustundi. Response stream ni UI chupistundi. Stop nokkithe generation aagali.

## Future agents kosam tappanisari rules

- **Documentation.** Root lo `AGENTS.md`, `CLAUDE.md`, desktop lo `AGENTS.md`, `GEMINI.md`, architecture docs lo paatha frontend rules ni replace cheyyali. Agents code raase mundu chadavalsina guides ni perla tho link cheyyali.

- **Versioned skills.** Avasaramaina GPUI Kit, Rust skills ni vaati reference files tho paatu Git lo version cheyyali. Fresh clone lo kuda ade guides andubaatulo undali. Ippudu GPUI Kit guides Git lo track avvatledu. `skills-lock.json` lo kuda levu. Guides ni repo lo pette mundu redistribution terms verify cheyyali.

- **Automated checks.** Rustfmt, Clippy, architecture checks tappanisari. Required guides miss ayina, desktop lo paatha web stack leda vere UI library malli add chesina checks fail avvali. Existing `scripts/architecture/check.ts` lo sidecar, AI SDK rules ni preserve cheyyali.

- **Manual review.** Automation tho verify cheyyaleni design, interaction, coding decisions kosam GPUI Kit guide checklists prakaram review chesi evidence record cheyyali.

## Implementation handoff

Oka agent ki oka phase assign cheyyandi. Phase 0 nunchi order lo vellali. Phase 8 pass ayye varaku current desktop default ga undali. Phase 9 lo okesari switch cheyyali. Ee plan implementation instructions maatrame. Ippatiki repo changes, build results leda runtime sign-off levu.

### Prathi agent ki common rules

- Root, target directory agent instructions, ee plan, previous phase report, current diff mundu chadavali. User changes ni preserve cheyyali. Bulk staging, cleanup, unrelated rewrites cheyyakudadhu.
- Native UI work ki `.agents/skills/gpui-kit-design-guides/SKILL.md` mariyu `references/design-guides.md` poorthiga chadavali. Tarvatha `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, relevant component docs, nearest implementation, tests, pinned crate source signatures chadavali. Bootstrap kosam `references/recipes.md` chadavali.
- GPUI Kit UI ki single authority. `gpui_kit` re-exports dwaara component, base, assets, platform APIs vaadali. Standalone `gpui-component` leda vere GPUI examples nunchi conflicting APIs import cheyyakudadhu. Guide lo leni style invent cheyyakudadhu. Conflict vaste exact reference, unresolved decision report cheyyali.
- Prathi Rust change ki applicable `.agents/skills/<name>/SKILL.md` chadavali. Common skills `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`. Build ki `rust-cargo-build`, `rust-dependencies`, `rust-stable`. Runtime ki `rust-concurrency`, `rust-http-client`, `rust-api-design`. Performance, docs ki `rust-performance`, `rust-documentation`. Phase report lo actual paths, versions, follow chesina rules, tests raayali.
- Prathi visible change ki behaviour owner, state lifetime, stable identity, keyboard, pointer, focus, overflow, theme tokens, failure states, regression test document cheyyali. GPUI Kit design review, coding checklists complete cheyyali. Human review, actual app testing evidence attach cheyyali. Automated lint okkate compliance ni prove cheyyadu.
- Prathi phase lo relevant architecture docs, matrix, tests same change lo update cheyyali. Required check skip, fail leda unavailable aithe OPEN ani raayali. Dependent phase start cheyyakudadhu. Missing evidence ni pass ani mark cheyyakudadhu.

### Phase 0 — Existing behaviour ki baseline

- `git status --short`, revision, local tool versions, existing uncommitted changes record cheyyali. Current checkout lo skill additions, deletions mariyu scripts changes unnayi. Vaati ownership assume cheyyakudadhu.
- Root, desktop instructions, active specs, plans, contracts, `docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `docs/architecture/*.json` compare cheyyali. Referenced constitution, template overrides, verification skill disk lo unnayo check cheyyali. Missing aithe gap record chesi applicable source of truth resolve cheyyali. Historical docs ni current evidence la treat cheyyakudadhu.
- `apps/desktop/src/App.tsx`, `features/`, `contracts/`, `transport/`, `platform/`, `apps/desktop/test/`, `apps/desktop/src-tauri/tests/` nunchi workflow inventory tayaru cheyyali. Actual Windows Tauri app ni authenticated sidecar tho run chesi baseline record cheyyali. Existing failures separate ga chupinchali.
- `features/plugins` inspection lo empty ga undi. Provider contracts lo plugin source undi. Existing plugin-backed workflows inventory lo pettali. Kotha plugin manager add cheyyakudadhu.
- **Pass** — Prathi existing workflow ki current behaviour, test, native target, error case, evidence location unna matrix undali. Existing build, tests, accessibility, startup, first response, long transcript behaviour ki baseline undali. Unsupported claims open ga undali.

### Phase 1 — Skills, agent instructions, checks

- Root `AGENTS.md`, `CLAUDE.md`, `apps/desktop/AGENTS.md`, `apps/desktop/GEMINI.md`, READMEs, applicable spec templates, architecture docs lo legacy, native paths separate ga define cheyyali. Native path meeda GPUI Kit rules immediate ga apply avvali. Existing app retire ayyevaraku legacy protections unchali. Backend rules marchakudadhu.
- Required skills, referenced guides, notices, source revisions, integrity hashes inventory cheyyali. GPUI Kit guides ki local license metadata confirm kaaledu. Redistribution terms verify chesi permitted files version cheyyali. Permission clear kaakapothe pinned source, hash, reproducible restore alternative document chesi versioned-skills requirement open ga unchali. `skills-lock.json` format support check chesi reconcile cheyyali.
- `scripts/lint.ts`, `scripts/architecture/check.ts`, rules, tests, `docs/architecture/{layers,ownership,contracts}.json` ki native path coverage add cheyyali. Local command, Windows CI lo same checks run avvali. Cargo metadata tho direct UI dependencies, source boundaries verify cheyyali. Transitive GPUI Kit internals ni ban cheyyakudadhu.
- **Pass** — Clean checkout lo required guides resolve avvali. Missing guide, wrong hash, forbidden UI dependency, native path lo web frontend file, invalid layer import fixtures checks ni fail cheyyali. Valid GPUI Kit usage, legacy app, Bun backend fixtures pass avvali.

### Phase 2 — Native Windows app feasibility

- Suggested stable path `apps/desktop/native/Cargo.toml`. Legacy `src/`, `src-tauri/` pakkana separate Rust binary start cheyyali. Packaging name collisions avoid cheyyali. First working build tho compiler, GPUI Kit version, features, lockfile pin cheyyali. Crate source tho local guides match avutunnayo verify cheyyali.
- Suggested responsibilities under `native/src/` — `main.rs` startup, `app.rs` root/window ownership, `platform/` OS integrations, `transport/` HTTP/SSE, `contracts/` typed payloads, `features/{providers,chat,settings}/` feature state and UI. Real consumer unnappude modules create cheyyali. File names, public surface guide prakaram adjust cheyochu. Empty scaffolding vaddu.
- Guide recipe tho real Windows window open cheyyali. Native keyboard input, tab focus, overlay dismissal, rendering, resizing, theme, accessibility support early ga test cheyyali. Visible UI kosam design guide mundu chadavali. Unsupported requirement ki blocker evidence raayali.
- **Pass** — Clean Windows build nunchi app open, interact, close cheyyagalagali. GPUI Kit test and real window evidence undali. Native app ki WebView2, Tauri, JS renderer avasaram undakudadhu. Existing app default gaane undali.

### Phase 3 — Rust host, vault, Bun lifecycle

- `src-tauri/src/{lib,commands,supervisor,state,token,vault,keychain,browser,error}.rs` audit cheyyali. Tauri-independent code reuse cheyyali. Rendu apps ki common code avasaram aithe oke ownership tho share cheyyali. Tauri-specific adapters legacy path lone undali.
- `SidecarLaunchConfig::default_workspace` manifest ancestors meeda depend avutundi. Dev root, supported launch override, release entry, Bun availability explicit ga resolve cheyyali. Developer machine path embed avvakudadhu. Existing Bun backend, AI SDK contracts unchanged.
- Vault, supervisor startup, loopback handshake, auth, health, bounded restart, manual restart, shutdown ni native runtime ki connect cheyyali. UI thread block cheyyakudadhu. Keychain service `dev.openagent.desktop`, provider account mapping, validated HTTPS opener preserve cheyyali. Secrets UI model, debug output, disk preferences, logs lo raakudadhu.
- **Pass** — App launch nunchi authenticated health success, invalid handshake rejection, missing Bun, vault failure, child crash, recovery, restart limit, invalid URL rejection test cheyyali. Exit tarvatha orphan child/listener undakudadhu. Keychain continuity ni safe test account tho verify cheyyali.

### Phase 4 — Transport and first working provider list

- `src/transport/sidecar-client.ts`, `tauri-ipc.ts`, `src/contracts/sidecar.ts`, actual sidecar routes compare cheyyali. Native transport lo payload once validate chesi typed domain events ivvali. UI views lo raw HTTP parsing vaddu.
- First end-to-end flow ga authenticated `/v1/providers/catalog` request nunchi native provider list display cheyyali. Loading, empty, failure, retry states test cheyyali. Contract fixtures lo invalid payload, timeout, stale connection, 401, disconnect, abort cover cheyyali.
- Existing retry semantics protect cheyyali. Provider write outcome unknown aithe automatic replay cheyyakudadhu. Reload cheyyamani chupinchali. SSE parser ki split frames, UTF-8 boundaries, malformed events, terminal events, cancellation, late events tests rayali.
- **Pass** — Real backend data native window lo kanipinchali. Reconnect tarvatha stale response current selection ni overwrite cheyyakudadhu. Duplicate connection write jaragakudadhu. Backend diff undakudadhu.

### Phase 5 — Providers, models, settings

- Existing `features/providers`, `features/settings`, `platform/appearance*`, provider UI tests ni reference ga teesukovali. GPUI Kit design guide tho navigation, Models & Providers, Sidecar, Appearance, Shortcuts redesign cheyyali. Running actions ki busy, error, recovery states undali.
- Built-in, compatible, plugin-backed providers, model catalog/search/selection, custom names, connect, rotate, disconnect, recovery, existing auth flows test cheyyali. OAuth/device flows lo sidecar owner gaane undali. Secret input ni submit/cancel tarvatha clear cheyyali. Raw keys fixtures, screenshots lo raakudadhu.
- First launch ki GPUI Kit defaults vaadali. Legacy localStorage ni read, migrate, clear cheyyakudadhu. Native app lo user marchina theme, aliases ni validated non-secret preferences ga save cheyyali. Restart, corrupt preferences, write failure, prior credentials test cheyyali.
- **Pass** — Existing provider selection usable avvali. Test provider tho lifecycle complete avvali. Settings keyboard tho operate cheyyagalagali. Existing credentials work avvali. Fresh preferences, restart persistence, diagnostics and restart evidence undali.

### Phase 6 — Chat and Agent

- `features/chat/session.ts`, `chatTypes.ts`, `chatHelpers.ts`, components, `chat-session`, `chat-streaming`, `agent-run` tests nunchi state transitions map cheyyali. Session state, active run, cancellation, terminal result ki single owner undali.
- Provider/model selection nunchi composer, send, transcript, partial output, tool states, usage, completion, error, cancel varaku real workflow implement cheyyali. `/v1/chat/stream`, `/v1/agent/run`, `/v1/agent/runs/{id}/cancel` existing contracts follow cheyyali. Chat stream stop, Agent server cancellation separate ga test cheyyali.
- Duplicate submit, rapid stop, model switch, window close, delayed event, disconnected stream, cancellation race cover cheyyali. Old run events next message lo raakudadhu. Long transcript, scroll position, keyboard focus, copy and existing shortcuts verify cheyyali.
- **Pass** — Real Windows app lo Chat, Agent rendu modes lo send, stream, stop, next send panicheyyali. Tool status terminal state lo settle avvali. Pre-existing scenarios ki equivalent Rust tests undali.

### Phase 7 — Complete redesign and parity review

- Phase 0 inventory lo migilina prathi workflow close cheyyali. Workbench layout, premium UI tests lo user behaviour ni preserve cheyyali. React DOM structure, paatha pixel layout ni acceptance criteria ga vaadakudadhu. Plugin-backed provider flow ki real evidence leda blocker record cheyyali.
- Design and coding guides checklists tho prathi screen review cheyyali. Window resize, minimum width, 200% text, keyboard-only operation, visible focus, Escape/focus return, screen reader labels, reduced motion, contrast, dark/light/system modes, loading, empty, disabled, errors verify cheyyali. Text contrast 4.5:1, meaningful UI boundaries and focus 3:1 target maintain cheyyali.
- Existing performance tests, representative datasets tho same machine lo startup, interaction, long list/stream responsiveness compare cheyyali. Regression vaste cause investigate chesi fix cheyyali. Existing thresholds ni silent ga weaken cheyyakudadhu.
- **Pass** — Matrix lo prathi behaviour ki test, real window evidence, review result undali. No dead controls, untested critical paths, unresolved design or accessibility failures.

### Phase 8 — Windows release rehearsal

- Native release build ni clean Windows environment lo test cheyyali. Tauri bundling remove chesthe resources, app icon, Bun runtime/prerequisite, sidecar entry, working directory, logs, upgrade path ela work avutayo document cheyyali. Repo checkout bayata launch chesi sidecar ready, chat, settings, exit verify cheyyali.
- Fresh profile, existing test profile rendu test cheyyali. Installed WebView2 presence meeda native renderer depend avvakudadhu. User machine nunchi WebView2 uninstall cheyyakudadhu. Previous working artifact, revision, launch instructions preserve chesi rollback rehearsal cheyyali.
- **Pass** — Same candidate revision meeda functional matrix, automated checks, accessibility/design review, native Windows runtime, docs/evidence anni pass avvali. Human reviewer test result undali. Edaina pending aithe old app default gaane untundi.

### Phase 9 — Single cutover and cleanup

- Phase 8 evidence verify chesaka oka reviewable change lo default launch, build, tests, packaging, CI, docs native app ki switch cheyyali. Retained Rust services, icons, tests, fixtures move ayyayani confirm chesaka maatrame obsolete React, Vite, Tailwind, Astryx, Tauri, WebView2 bindings and desktop TS tooling remove cheyyali.
- Root `package.json` nunchi obsolete desktop typecheck step remove chesi backend and scripts checks preserve cheyyali. `bun.lock`, Cargo lockfile, architecture rules, ownership, lint, docs update cheyyali. Temporary legacy exceptions remove cheyyali. Historical specs ni historical ga label cheyyali. Shared assets, user files, backend code ki blanket deletion vaddu.
- Final clean checkout lo commands, Windows release launch, all workflows, credential continuity, shutdown malli verify cheyyali. Final diff backend scope ni daataledani check cheyyali. Final revision meeda evidence refresh cheyyali.
- **Pass** — Default desktop Rust + GPUI Kit tho nadavali. Legacy frontend dependency checks pass avvali. User-visible failure vaste rollout aapi previous verified artifact ki revert cheyyali. User data reset cheyyakudadhu. Cause, fix, repeat test evidence record cheyyali.

## Verification commands

Repo root nunchi run cheyyali. Native commands Phase 2 lo proposed manifest create ayyaka apply avutayi. Path maarithe CI, docs, commands kalisi update cheyyali. Ivi run chesina results kaavu.

```powershell
bun run typecheck
bun run lint
bun run check:arch
bun test
cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check
cargo check --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets
cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/native/Cargo.toml --locked
cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --release
cargo run --manifest-path apps/desktop/native/Cargo.toml --locked --release
```

Legacy app active ga unnappudu existing desktop tests, `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked` kuda run cheyyali. Phase 1 lo skill integrity, dependency checks ni local lint and CI ki wire cheyyali. Native tests tho paatu real Windows run compulsory. Release build run okkate packaged launch proof kaadu.

## Next agent ki copy cheyyalsina prompt

> Attached OpenAgent migration plan chadivi first incomplete phase maatrame implement cheyyi. Phase 0 nunchi start cheyyi. Previous report, repo instructions, dirty files, required local skills and references verify cheyyi. GPUI Kit guides lo unna patterns maatrame vaadu. Bun sidecar, AI SDK marchaku. Existing desktop ni Phase 9 varaku default ga unchu. Current phase tests, docs, matrix update chesi evidence ivvu. Blocker unte OPEN ani record cheyyi. Next phase automatic ga start cheyyaku.

## Phase report template

- Phase number, status PASS leda OPEN, tested revision, uncommitted diff scope
- Chadhivina skills, guide sections, dependency versions, decisions
- Changed files, covered workflows, architecture matrix references
- Commands, pass/fail counts, skipped checks and reasons
- Windows build, runtime scenarios, sanitised logs or screenshots, human review
- Remaining issues, rollback steps, next eligible phase and prerequisites
