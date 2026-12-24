# Matcha Files — Render Proof

Self-contained `2400x1500` HTML render proof (`index.html`) with no external assets or JS frameworks.

## Headless Chrome Screenshot Command

From `~/workspace/swarm2-hermes/render/`:

```bash
~/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell \
  --screenshot \
  --window-size=2400,1500 \
  file:///home/hatch/workspace/swarm2-hermes/render/index.html
```

To write the screenshot to a specific output path:

```bash
~/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell \
  --screenshot=/home/hatch/workspace/swarm2-hermes/render/matcha-files-2400x1500.png \
  --window-size=2400,1500 \
  file:///home/hatch/workspace/swarm2-hermes/render/index.html
```

If running as `root` in a container, add `--no-sandbox` before `--screenshot`.
