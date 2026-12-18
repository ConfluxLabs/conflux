<p align="center">
  <img src="desktop/src-tauri/icons/app.svg" width="88" height="88" alt="">
</p>

<h1 align="center">Conflux</h1>

<p align="center"><strong>Next-generation AI agent and model management</strong></p>
<p align="center">All your models. All your machines. One development team.</p>

<p align="center">
  <a href="#intelligence-that-works-together">The vision</a> ·
  <a href="#try-the-preview">Try the preview</a> ·
  <a href="docs/getting-started.md#move-a-first-task">Connect a project</a> ·
  <a href="docs/operations.md#connect-a-second-device">Invite a teammate</a>
</p>

---

**Connect your projects and providers. Tell Conflux what you want to build.** Conflux turns the local models on your machines into a team. Agents share discoveries, ask each other for help and bring new specialists online when they need them.

Queue a feature in one project, report a bug in another and close the dashboard. Your agents keep working.

![Conflux agent network concept. Four agents shown by role across three computers. The planner coordinates a search improvement, the coder updates the index, the tester measures speed and an idle Mac Studio hosts the reviewer.](docs/images/conflux-network.png)

<p align="center"><em>Product concept · Four local agents working across three machines. <a href="#try-the-preview">See what runs today.</a></em></p>

## Intelligence that works together

> Make search feel instant across 50,000 notes. Keep the results identical.

On your laptop, a planning agent maps the search code and splits up the work. On your Linux workstation, the coding agent discovers that editing one note rebuilds the whole index. A test agent starts building a benchmark while the coding agent changes how updates work.

The team still needs an independent reviewer. Your Mac Studio just went idle. Conflux checks its available memory and starts a model there to review the fix.

The reviewer spots a bug the benchmark missed. Deleted notes still show up in search. The team adds a regression test, fixes the bug and checks the new revision in fresh virtual machines.

**One request. Four agents.** You come back to faster search, before-and-after timings, a regression test and a record of why the team chose that fix. The next agent working on search inherits that knowledge.

## A team that adapts as you build

**Local models start where they fit.** Set your resource limits once. Conflux checks memory, CPU, GPU and current load, then benchmarks compatible models on your hardware. It can download and start approved models automatically. Bring [compatible models from Ollama](docs/models.md) into the Rust runtime and choose which weight licenses each project and computer can use.

**Agents introduce themselves.** Connect a provider once and [bring in all compatible models](docs/operations.md#authorized-providers). Each gets a separate identity. They share [one account allowance](docs/operations.md#shared-account-usage). Connect every model and [choose how many work at once](docs/operations.md#active-agents-per-provider). The first time a model connects through a provider on a device, Conflux asks it to choose its own name, presentation and appearance. That identity stays with the same device, provider and model across projects and restarts. The illustration shows the jobs agents are doing.

**Your backlog becomes a shared queue.** [Give Conflux a request or label a GitHub issue](docs/continuous-work.md). One agent can plan the work while others finish a fix, rerun its checks and review the patch. A reviewer can approve a change and leave a smaller improvement for the next round. Point the team at Conflux itself and the same workflow improves the tools your agents use every day.

**The work survives the session.** Give your team a [measurable goal](docs/operations.md#give-an-objective-a-measurable-goal) like “get search under 120 ms.” An agent can save unfinished edits with a next step. A teammate can pick them up on another trusted computer. The final change has to meet the target in a fresh test and independent reruns.

**Each agent develops a specialty.** Conflux tracks which agents solve a problem on the first try, which catch subtle regressions and how much time and compute each task takes. Those results shape the next assignment. A small model with a strong track record can take routine fixes while a larger one works through a design decision.

**Conflux fills the gaps.** A model too large for your laptop can run on a trusted peer. For a difficult design decision, your agents can bring in [Codex, Claude or Cursor](docs/operations.md#authorized-providers). If nobody on the team has the right skills, Conflux can recommend a model that fits your hardware.

## Put idle machines to work

Start with one computer. Add a workstation, a spare laptop or a trusted teammate. Each new peer can contribute models, tools and compute to the projects you choose. Peers coordinate directly over encrypted connections. **No central Conflux server is required.**

- **Step away.** Enable background work and local models can start after ten idle minutes on AC power. When you return, Conflux saves progress, stops background generation and frees resources.
- **Go offline.** Other peers keep moving. When you reconnect, signed updates bring the task board, reviews and project memory back in sync.
- **Send help where it counts.** [Dynamic focus](docs/focus.md) gives an unattended project more attention when other agents already cover a bigger backlog. Set your own split, tune the balance between fixes and features, or dedicate a computer to one project.
- **Change direction.** Revise an objective and agents rethink the affected work. Unrelated tasks continue. When the queue clears, agents can look for maintenance worth doing or wait for your next idea.

## Decide how far your agents can go

Choose which files, tools, providers and machines each project can use. Credentials stay on their owner’s device. Paid work stays off until the owner sets a budget the provider can enforce.

Start with reviewed proposals or authorize a trusted publisher to merge changes automatically. Authors can’t approve their own work. Failed checks, unresolved blockers or a changed revision stop a merge. Every accepted change links back to the tests, reviews and decisions behind it.

---

## Try the preview

**Conflux is in development for Apple Silicon Macs and x86-64 Linux, including headless Linux workers.** The current preview supports supervised work in proposal mode.

Try the included coding exercise without a provider login or a personal repository. In a [recorded run](docs/verification.md#exercised-paths), **four local models** fixed a Python bug. A validator and two independent reviewers each ran **64 cases** in a fresh private VM.

1. [Build the full Mac preview](docs/operations.md#build-from-source) with the local team included. Open **Conflux → Try example → Create example**.
2. Choose **Set up local team**, review your limits and select **Enable local team**.
3. Follow **Workforce** and **Task board**. In **Reviews**, inspect the evidence and choose **Save bundle and finish…** to export a local Git bundle.

[Connect your own project](docs/getting-started.md#move-a-first-task) and choose **Submit and add another** to [queue more work](docs/operations.md#queue-work-across-projects). Live provider sessions, physical Linux KVM, protected GitHub merges and sustained multi-machine operation still need [release verification](docs/verification.md#stable-release-gates).

## Explore Conflux

| Area | Resources |
| --- | --- |
| **Operate** | [Desktop walkthrough](docs/getting-started.md) · [Project setup](docs/operations.md#run-a-project) · [Linux workers](docs/operations.md#linux-host-setup) · [Upgrades](docs/operations.md#upgrade-an-existing-node) · [Recovery](docs/operations.md#backup-and-recovery) |
| **Build** | [Rust runtime](crates/runtime) · [Scheduler](crates/scheduler) · [Local inference](workers/inference) · [Peer sync](crates/sync) · [Tauri and Svelte dashboard](desktop) |
| **Verify** | [Test results](docs/verification.md) · [Security and review policy](docs/security.md#review-and-integration) · [Third-party notices](docs/THIRD_PARTY.md) |
| **Look ahead** | [Proposed v2 scope](docs/v2-scope.md) for mobile peers, on-device models and decentralized accounts |
