<p align="center">
  <img src="docs/banner.png" alt="Pokko Burrow: a computer of their own for your Poks" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MITNC--1.0-18181c?style=flat-square&labelColor=35353b" alt="MITNC-1.0 license"></a>
  <img src="https://img.shields.io/badge/Rust-agent-18181c?style=flat-square&labelColor=35353b" alt="Agent written in Rust">
  <img src="https://img.shields.io/badge/Docker-required-18181c?style=flat-square&labelColor=35353b" alt="Needs Docker">
  <img src="https://img.shields.io/badge/status-early-18181c?style=flat-square&labelColor=35353b" alt="Early stage">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-a-pok-can-do-in-there">Features</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#safety">Safety</a>
</p>

---

A **burrow** is a small Linux desktop running on your server, just for your [Poks](https://github.com/open-pokko/open-pokko). They browse, install things, write code and make a mess in there. You watch from your browser, and grab the mouse whenever you like.

Your own computer stays out of it. If a burrow breaks, delete it and dig a new one.

<p align="center">
  <img src="docs/live.png" alt="The live desktop in Open-Pokko: a browser and a terminal running inside the burrow" width="100%">
</p>

## Quick start

You need Docker, and a running Open-Pokko.

```bash
git clone https://github.com/open-pokko/burrow.git
cd burrow
./burrow new pip http://localhost:3000
```

The first build takes a few minutes. Then it asks for your Open-Pokko email and password, once.

If Open-Pokko runs in Docker on the same machine, join its network instead:

```bash
BURROW_NETWORK=open-pokko_default ./burrow new pip http://pokko:3000
```

Even simpler: let Open-Pokko make them. Add `burrows` to `COMPOSE_PROFILES` in Open-Pokko's `.env` and run `docker compose up -d`: you get a **Give it a desktop** switch when you create a Pok, and a **Create a desktop** button in **Computers**. It uses the published image, `ghcr.io/open-pokko/burrow`, and hands the burrow its address and token (`BURROW_URL`, `BURROW_TOKEN`), so there is nothing to pair.

In Open-Pokko:

1. Open a Pok's notebook and switch **Computer** on. If you have several computers, pick this burrow.
2. Ask it something: *“Go to Wikipedia and make me a file that sums up the page about burrows.”*
3. Open **Computers** and click **Take control** to watch: the desktop opens in its own window.

> [!TIP]
> To let the Pok *see* the screen and click around, use a model that reads images. With a text-only model it can still use the terminal and files.

## What a Pok can do in there

| | |
|---|---|
| ⌨️ **Run commands** | A real shell, with Python, git, curl and friends |
| 📁 **Keep files** | Its home folder survives restarts and updates |
| 🌐 **Browse** | A real Chromium, with its cookies and sessions. The Pok reads pages as text with numbered buttons (any model with tools will do), and can connect Gmail, Google Calendar and other services for you, and sign in to your mail (Outlook, school or company SSO): it types your address, you approve on your phone, and you only type a password on the live desktop if one is asked for |
| 📬 **Watch your mail** | Thunderbird, set up by the Pok with your address: you sign in once (number on your phone), then every new mail wakes the Pok up, which sends you login codes, magic links and what matters |
| 🔎 **Search your mail** | Searches and reads Thunderbird's mailbox, and fetches the sign-in codes sites email to you, by itself |
| 👀 **See the screen** | Screenshots for models that read images; for the others, the screen read as text (Tesseract) with the open windows |
| 🖱️ **Click and type** | Click on a word seen on screen, open or bring an app to the front, mouse, keyboard and scrolling |
| 📎 **Swap files** | Hands you what it downloaded, and attaches the files you send it to web forms |

And you can do all of it too, from the live view: log into a site for your Pok, solve a captcha, or fix what it got wrong.

<p align="center">
  <img src="docs/desktop.png" alt="The burrow's desktop" width="80%">
</p>

## Managing burrows

One burrow per Pok, or one for the whole crew: your call.

| Command | |
|---|---|
| `./burrow new <name> <url>` | Dig a new one and connect it |
| `./burrow list` | See them all |
| `./burrow logs <name>` | Follow what happens inside |
| `./burrow stop <name>` / `start <name>` | Put it to sleep, wake it up |
| `./burrow update` | Rebuild and restart every burrow, files kept |
| `./burrow auto-update on` | Do it by itself every night around 4:00 (`git pull`, then the same as `update`, only when there is something new). `off` to stop, `status` to check |
| `./burrow rm <name>` | Delete it, files included |

A burrow uses about 35 MB of memory when idle, around 270 MB with a web page open. The image takes about 1.6 GB of disk, shared by all burrows.

| Option | Default | |
|---|---|---|
| `BURROW_MODE` | `bypass` | `bypass` never asks, `ask` asks before every change, `auto` lets harmless things through, `plan` only looks |
| `BURROW_MEMORY` | `2g` | Memory limit |
| `BURROW_NETWORK` | `bridge` | Docker network to join, for instance the one of your Open-Pokko containers |

```bash
BURROW_MODE=ask ./burrow new careful-pip https://pok.example.com
```

## How it works

```mermaid
flowchart LR
  you([You]) -- watch and take over --> web[Open-Pokko]
  pok([Your Pok]) -- tools --> web
  subgraph burrow [Burrow container]
    agent[pokko-burrow] --> desktop[Virtual desktop<br>Chromium · terminal · files]
  end
  agent -- "anything to do?" --> web
```

The burrow calls your instance and asks for work. **It opens no port**, so there is no VNC or SSH to secure, and it works behind any router.

The mode is set where the burrow runs. The web interface cannot change it.

## Safety

The container runs as a normal user, with every Linux capability dropped and no way to gain privileges. The token it holds can only receive work: it cannot sign in to your account.

Still, keep in mind:

- **A container is not a virtual machine.** It is a good fence, not a vault.
- **It has network access**, including to your local network.
- **Whatever you sign into inside a burrow, your Pok can use.** Don't log into your bank in there.
- **Web pages can try to trick an AI.** If that matters, use `BURROW_MODE=ask`.
- Chromium runs without its own sandbox inside the container.

## Troubleshooting

**"Cannot reach the server" with a local instance.** Your firewall is probably blocking containers. With ufw, replace 3000 with your port:

```bash
sudo ufw allow in on docker0 to any port 3000 proto tcp
```

**The Pok says it cannot see the screen.** Choose a model that accepts images.

**A site asks to prove you're human.** Open the live view and do it yourself. Poks don't try to get around it.

## Development

```bash
cargo test
docker build -t pokko-burrow .
```

End-to-end tests with a real burrow live in Open-Pokko: build the image as `pokko-burrow:latest`, then run `web/tests/e2e/run.sh` there.

Adding an action for the Poks (a new job `kind`, a program on the desktop)? Follow the tool guide of Open-Pokko first: [`web/lib/server/OUTILS.md`](https://github.com/open-pokko/open-pokko/blob/main/web/lib/server/OUTILS.md) (in French). It explains how to make tools any model uses correctly, and how to test them end to end with a real burrow.

## Contributing

Issues and pull requests are welcome: start with the [guide](https://github.com/open-pokko/.github/blob/main/CONTRIBUTING.md). Found a security problem? [Report it privately](https://github.com/open-pokko/.github/blob/main/SECURITY.md).

## Related

- [Open-Pokko](https://github.com/open-pokko/open-pokko): the crew itself
- [Pokko Nest](https://github.com/open-pokko/nest): let your Poks work on *your* computer

## License

[MITNC-1.0](LICENSE): MIT-style terms for everyone except Anthropic, PBC. It is source-available, not an OSI-approved open source license. Third-party code keeps its own license, and versions published before this change stay under MIT.
