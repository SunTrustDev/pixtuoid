# Pixtuoid for Orca

Your coding agents as a pixel-art office in [Orca](https://github.com/stablyai/orca)'s
right sidebar, seated by project.

- **Status bar:** how many agents are working and how many wait for you. Press it
  to show the office.
- **Panel:** press an agent to open its terminal, or a floor in the list to go there.

The plugin starts `pixtuoid web` when none is running, and stops it with Orca.
Agents show up once their CLI is connected: `pixtuoid connect <source>`.

## Build and install

```sh
scripts/build-orca-plugin.sh
orca plugin install target/orca-plugin
```

Orca shows what the plugin may do and asks before turning it on.

## Work on it

The page itself is `pixtuoid web`'s, in `crates/pixtuoid/src/web/`; only
`panel/link.js` and `panel/panel.css` are the panel's own.

```sh
orca plugin types integrations/orca
orca plugin test integrations/orca
```
