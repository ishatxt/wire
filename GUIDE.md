# `wire` Setup & Test Guide

A complete, button-by-button guide built directly from the `wire` codebase (`crates/wire-daemon/assets/dashboard.html`, `crates/wire-gui/src/lib.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/admin.rs`, `crates/wire-daemon/src/oauth.rs`, `crates/wire-tunnel/src/lib.rs`, `crates/wire-tools/src/fs_ops.rs`, `install.sh`, `install.ps1`, and `site/index.html`).

> **Quick word guide:**
> - **Localhost (`127.0.0.1`)**: A private address that means "this exact computer right now." Nobody else on the internet can see it.
> - **Port (`5555` or `55555`)**: Like an apartment number on your computer so the right program answers the door.
> - **Tunnel**: A safe, locked doorway that lets a website AI (like Claude.ai or ChatGPT Web) talk to `wire` on your computer.
> - **API Key / Bearer Token**: A long secret password (starts with `wire_`) that proves an AI is allowed to talk to `wire`.
> - **Diff**: A preview showing lines that will be removed (`−`) and lines that will be added (`+`).
> - **Repo Jail**: A locked fence around one folder. The AI can only see and edit files inside that fence.
> - **CORS (cross-origin check)**: A browser safety rule that blocks random websites from quietly clicking buttons inside your `wire` dashboard.

---

## Phase 1: What You Need Before Starting

1. **No browser extension is needed.** `wire` is its own desktop app and local server (a helper program that runs quietly on your computer).
2. **Operating system:** Linux (`x86_64`) or Windows (`x86_64`, Windows 10/11). There is no official macOS build in this project.
3. **A web browser** (for the dashboard if you run the command-line version, or to open web AIs like Claude.ai and ChatGPT).
4. **A safe test folder on your computer.** Create a brand-new empty folder first (for example, `wire-test`) so you don't touch any real project.
5. **Permission to write files** inside that test folder (normal folders inside your own Home / Documents / Desktop folder work fine).
6. **If you want to connect a Web AI (Claude.ai or ChatGPT Web):** Install **one** of these tunnel tools so `wire` can create a public `https://` address:
   - **`cloudflared`** (used by **`Cloudflare quick`** and **`Cloudflare named`**):
     - Windows: `winget install --id Cloudflare.cloudflared`
     - Linux: install from `https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/` (or `brew install cloudflared`)
   - **`ngrok`** (used by **`ngrok`**):
     - Windows: `winget install ngrok.ngrok`
     - Linux: install from `https://ngrok.com/download` (or `brew install ngrok`)

### Install and Start `wire`

1. **Install `wire` (pick ONE way):**
   - **Option A — Download the app from `site/index.html`:**
     - **Linux Desktop:** Click **`Download AppImage`** (or **`Download Desktop App`**). Double-click the downloaded `wire-x86_64.AppImage`.
     - **Windows Desktop:** Click **`Download .zip`**, unzip it, and double-click `wire.exe`.
     - **Linux server/command line:** Click **`Download .tar.gz`**, extract it, and run `./wire start`.
   - **Option B — One-line installer (Linux terminal):**
     - Run `curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash`.
     - When the menu appears, type **`1`** and press Enter for **`[1] Download & Install wire`**.
     - Next menu: type **`1`** and press Enter for **`[1] Desktop AppImage`**.
   - **Option C — One-line installer (Windows PowerShell):**
     - Run `irm https://raw.githubusercontent.com/ishatxt/wire/main/install.ps1 | iex`.
     - At **`Choose an option [1-4]`**, type **`1`** and press Enter for **`[1] Download & Install wire`**.
     - At **`Create a Desktop shortcut for wire.exe? [Y/n]`**, press Enter (yes).
   - **What should appear:** A dark window titled **`wire — Direct OS Control`** opens. After a short opening animation, a popup titled **`Set up wire`** appears over the dashboard. A small `wire` icon also appears in your system tray near the clock.
   - **If it doesn't appear:**
     - On Linux, if the AppImage refuses to open, run it with `APPIMAGE_EXTRACT_AND_RUN=1 ./wire-x86_64.AppImage`.
     - If you started `wire` from a terminal with `wire start`, open `http://127.0.0.1:5555/` in your browser instead.
     - If the top bar shows **`OFFLINE`** and a red banner says **`Can't reach the wire daemon`**, start `wire` again (or double-click `wire.exe` / `wire.AppImage`).

2. **Double-check that `wire` is really running.**
   - Look at the top bar inside **`wire — Direct OS Control`** (or `http://127.0.0.1:5555/`).
   - **What should appear:** Next to **`LATENCY`**, you see a green pulsing dot and the word **`ONLINE`**. In the bottom-left corner of the sidebar, you also see **`ONLINE`** and a **`Memory`** number.
   - **If it doesn't appear:** If it says **`CONNECTING`**, wait 3 seconds. If it turns red **`OFFLINE`**, run `wire start` in a terminal, or run `wire doctor` to check if another program is using port `5555` or `55555`.

---

## Phase 2: Link Your Test Folder (Repo Jail)

> **Important quirk in the code:** The **`Set up wire`** popup has a **`Choose a folder`** step, **but it does NOT have a `Browse` button**. Use **`Repo Jails`** instead to get a real **`Browse`** button so you don't have to type folder paths by hand.

1. **Close the popup to reach the `Browse` button.**
   - Click **`Go to dashboard`** (bottom-right of the **`Set up wire`** popup) — or click the **`X`** icon (`aria-label="Close"`) in the top-right corner of the popup.
   - **What should appear:** The main **`Mission Control`** dashboard. In the top bar, you see **`Turbo`** | **`Guarded`**.
   - **If it doesn't appear:** Press `Escape` on your keyboard to close the popup.

2. **Make sure `Guarded` mode is turned ON (so nothing changes without asking you first).**
   - In the top bar (just left of the bell icon), click **`Guarded`**.
   - **What should appear:** A toast message says **`Guarded mode on. Edits and commands wait for you.`**, and **`Guarded`** stays highlighted.
   - **If it doesn't appear:** Click **`Settings`** in the left sidebar and turn on the **`Guarded mode`** switch. (You can also right-click the `wire` tray icon near your clock and verify it says **`Disable Guarded Mode`** — that means Guarded Mode is currently ON.)

3. **Open the `Repo Jails` page.**
   - In the left sidebar under **Platform**, click **`Repo Jails`**.
   - **What should appear:** A page titled **`Repo Jails`** with the subtitle *"Folders your AI tools are allowed to use."* If no folders are linked yet, you see a box saying **`No folders yet`**.
   - **If it doesn't appear:** On narrow screens, click the two-line menu button (`aria-label="Open menu"`) in the top-left corner first, then click **`Repo Jails`**.

4. **Open the add-folder form.**
   - Click **`Add folder`** (in the top-right corner of the **`Repo Jails`** page, or inside the **`No folders yet`** box).
   - **What should appear:** A form opens with:
     - **`Folder path`** input + **`Browse`** button right next to it
     - **`Short name`** input
     - **`Note (optional)`** input
     - Checkbox: **`Read-only: AI can look but not change anything`**
     - Submit button: **`Add folder`** (bottom-right of the form)
   - **If it doesn't appear:** Click **`Add folder`** once more.

5. **Pick your `wire-test` folder.**
   - Click **`Browse`** (right next to the **`Folder path`** box).
   - **What should appear:** A folder picker window titled **`Select Project Folder for wire`**.
   - Select your `wire-test` folder and confirm in your computer's dialog.
   - **Expected result after picking:** A toast says **`Folder selected`**, **`Folder path`** fills in automatically, and **`Short name`** fills in automatically (for example, `wire-test`).
   - **If it doesn't appear:** If you see a toast saying **`Folder picker unavailable here — type the path manually`**, click inside **`Folder path`** and type/paste the full path yourself (e.g., `C:\Users\You\Desktop\wire-test` on Windows or `/home/you/wire-test` on Linux). Make sure **`Short name`** only uses letters, numbers, `-`, or `_`.

6. **Leave `Read-only` UNCHECKED so the test can edit a file.**
   - Look at the checkbox **`Read-only: AI can look but not change anything`**. Make sure it is **unchecked**.
   - **What should appear:** An empty checkbox.
   - **If it's checked:** Click it once to uncheck it.

7. **Save the linked folder.**
   - Click **`Add folder`** at the bottom-right of the form (not the top-right button).
   - **What should appear:** A toast says **`Folder added`**, the form closes, and a new card appears named **`wire-test`** (your short name) with:
     - Pill badge: **`Can edit`**
     - Three switches: **`Read-only`** (OFF), **`Hide secrets`** (ON), **`Sandbox commands`** (ON)
     - Buttons: **`Copy endpoint`** and **`Remove`**
     - In the left sidebar, **`Repo Jails`** now shows **`1`** next to it.
   - **If it doesn't appear:** Read the error toast:
     - **`directory does not exist: ...`** → Check for typos in **`Folder path`**.
     - **`path is not a directory: ...`** → Pick a **folder**, not a single file.
     - **`invalid slug; use 1..=64 ASCII letters, digits, '-' or '_'`** → Remove spaces or symbols from **`Short name`**.

---

## Phase 3: Create Your Secret API Key

> On first launch, `wire` silently creates a hidden key named `desktop-default` inside its encrypted vault, but never shows it on screen. Create one new key here so you can copy and paste it into your AI.

1. **Open the `API Keys` page.**
   - In the left sidebar under **System**, click **`API Keys`**.
   - **What should appear:** A page titled **`API Keys`** with fields **`Name`**, **`Can use`**, **`Expires`**, and a **`Create key`** button.
   - **If it doesn't appear:** Press `Ctrl K` (Windows/Linux) or `⌘K` (Mac) to open the search box, type `API Keys`, and press Enter.

2. **Fill in the key form.**
   - Click **`Name`** (placeholder `gemini-laptop`) and type a friendly name, like `my-test-ai`.
   - Click **`Can use`** dropdown and select **`Only wire-test`** (using the short name of your folder from Phase 2).
   - Click **`Expires`** dropdown and leave it on **`Never`** (or pick **`In 1 hour`** / **`In 24 hours`** for testing).
   - **What should appear:** All three boxes show your choices.
   - **If `Only wire-test` isn't listed:** Go back to **`Repo Jails`** and finish Phase 2 first.

3. **Create and copy the key right away.**
   - Click **`Create key`**.
   - **What should appear:** A toast says **`Key created`**, a box appears underneath with the note **`Copy it now. wire stores only a hash and can't show it again.`**, your secret `wire_...` key, and a **`Copy`** button.
   - Click **`Copy`** inside that box.
   - **What should appear:** A toast says **`Key copied`**. (The key is also automatically filled into the **`Key`** box on the **`Tunnels`** and **`Setup Guide`** pages for this session.)
   - **If it doesn't appear:** Select the `wire_...` text with your mouse and copy it (`Ctrl+C` / `⌘C`). Keep it handy until Phase 5 is finished — once you refresh the page, `wire` can never show it again.

---

## Phase 4: Turn On a Public HTTPS Tunnel (Required for Web AIs Only)

> **Skip this phase** if you are only connecting **Claude Code**, **Gemini CLI**, **Cursor**, or **Windsurf** on the same computer.
> **Do this phase** if you are connecting **Claude.ai (Web & Mobile)** or **ChatGPT (Web)**, because websites on the internet cannot reach `http://127.0.0.1`.

1. **Open the `Tunnels` page.**
   - In the left sidebar under **Network & extensions**, click **`Tunnels`**.
   - **What should appear:** A page titled **`Tunnels`** with a **`Current endpoint`** card showing pill **`Local`** and a URL like `http://127.0.0.1:55555/mcp`.
   - **If it doesn't appear:** Press `Ctrl K` / `⌘K`, type `Tunnels`, and press Enter.

2. **Turn on `Cloudflare quick` (easiest, 1 click).**
   - Under **`Current endpoint`**, click the card button **`Cloudflare quick`** (subtitle: `Temporary public URL`).
   - Click **`Apply`** (bottom-right of that form).
   - **What should appear:** A toast says **`Starting the tunnel`**. The pill changes from **`Local`** to **`Starting`**, and after a few seconds turns green **`Public`**. The URL changes to something like `https://random-words.trycloudflare.com/mcp`.
   - **If it doesn't appear:**
     - If the pill turns red **`Tool not installed`**, read the yellow warning box directly above the buttons — it tells you the exact command to install `cloudflared`. After installing it, restart `wire` and click **`Cloudflare quick`** → **`Apply`** again.
     - If it says **`Failed`**, check your internet connection, click **`Refresh`** (top-right), or try **`ngrok`** instead (if you have an ngrok account, click **`ngrok`**, paste your token into **`Token`**, leave **`Domain`** blank unless you have one, and click **`Apply`**).

---

## Phase 5: Connect Each AI (Claude, ChatGPT, Gemini, Cursor/Windsurf)

Scroll down on the **`Tunnels`** page to the **`Connect your AI`** card (or open **`Setup Guide`** in the sidebar and click step **`3 Connect your AI`**).

1. **Select your folder and paste your key once.**
   - In **`Folder`**, make sure **`wire-test`** is selected.
   - In **`Key`**, make sure your `wire_...` key is filled in (if empty, paste the key you copied in Phase 3).
   - **What should appear:** The code box below replaces `YOUR_WIRE_KEY` with your real `wire_...` key.
   - **If it still shows `YOUR_WIRE_KEY` in pink:** Paste your key into the **`Key`** field.

Now pick the AI you want to connect:

### Option A: Connect **Claude.ai (Web & Mobile)**

1. **Make sure Phase 4 (`Cloudflare quick` / `Public`) is ON.**
   - In **`Connect your AI`**, click the tab **`Claude.ai (Web & Mobile)`**.
   - **What should appear:** The box shows:
     - `URL:   https://<your-tunnel>.trycloudflare.com/mcp/d/wire-test`
     - `Token: Bearer wire_...`
     - Underneath, a note reminds you: *"Web AIs require a public HTTPS URL — turn on Cloudflare Quick Tunnel (1 click) in the Tunnels tab if you are currently on Local Only."*
   - **If the URL still says `https://<tunnel>/mcp/d/wire-test`:** Your tunnel is NOT online yet. Go back to Phase 4 and wait until the pill says **`Public`**.

2. **Copy the snippet.**
   - Click **`Copy`** (next to the code box).
   - **What should appear:** A toast says **`Config copied`**.

3. **Paste it into Claude.ai** *(exact steps printed inside `wire`'s own `Claude.ai (Web & Mobile)` tab)*:
   - Open Claude.ai.
   - Go to **Settings → Connectors → Add Custom Connector**.
   - Paste the **URL** (`https://.../mcp/d/wire-test`) and the **Bearer Token** (`wire_...` or `Bearer wire_...`, depending on what the connector form asks for).
   - *(If Claude.ai opens a `wire` browser approval page titled **`Authorize MCP Client — wire`**, read the heading **`Authorize <name>`** and click **`Authorize`** — click **`Deny`** if you didn't start it.)*
   - **Expected result:** Claude.ai shows the connector connected and lists `wire`'s tools (like `read_file`, `write_file`, `edit_file`, `list_dir`).
   - **If it doesn't appear:** Make sure you copied the **entire** `https://...` URL including `/mcp/d/wire-test`, and that your key scope is `Only wire-test` or `Everything`.

### Option B: Connect **ChatGPT (Web)**

1. **Make sure Phase 4 (`Cloudflare quick` / `Public`) is ON.**
   - In **`Connect your AI`**, click the tab **`ChatGPT (Web)`**.
   - **What should appear:** The box shows your live `https://.../mcp/d/wire-test` URL and `Token: Bearer wire_...`.
   - **If it still shows `https://<tunnel>`:** Go back to Phase 4 and wait for **`Public`**.

2. **Copy the snippet.**
   - Click **`Copy`** (next to the code box).
   - **What should appear:** A toast says **`Config copied`**.

3. **Paste it into ChatGPT (Web)** *(exact steps printed inside `wire`'s own `ChatGPT (Web)` tab)*:
   - Open ChatGPT on the web.
   - Go to **Plugins → + Add Custom MCP Server**.
   - Paste the **HTTPS URL** (`https://.../mcp/d/wire-test`) and the **Auth Token** (`Bearer wire_...`).
   - *(If ChatGPT opens a `wire` browser page titled **`Authorize MCP Client — wire`**, click **`Authorize`**.)*
   - **Expected result:** ChatGPT accepts the custom MCP server and can see `wire`'s tools.
   - **If it doesn't appear:** Make sure you are on `https://` (not `http://127.0.0.1`), and check **`Tunnels`** still says **`Public`**.

### Option C: Connect **Gemini CLI** (and **Claude Code**)

> **Note:** In this codebase, Gemini connects through **Gemini CLI** (`~/.gemini/settings.json`). There is **no** setup tab or connector guide for **Gemini Web** (`gemini.google.com`).

1. **Copy the config from `wire`.**
   - In **`Connect your AI`**, click the tab **`Claude Code / Gemini CLI`**.
   - **What should appear:** The code box shows:
     - Top: a **`# Claude Code`** terminal command starting with `claude mcp add --transport http wire ...`
     - Bottom: a **`# Gemini CLI (~/.gemini/settings.json)`** JSON block with `"httpUrl"` and `"Authorization": "Bearer wire_..."`.
   - Click **`Copy`**.
   - **Expected result:** A toast says **`Config copied`**.

2. **For Gemini CLI:**
   - Open (or create) `.gemini/settings.json` inside your Home folder (`~/.gemini/settings.json` on Linux, or `C:\Users\You\.gemini\settings.json` on Windows).
   - Paste **only the JSON block** (everything starting from `{` down to `}`) and save the file.
   - Restart Gemini CLI.
   - **Expected result:** Gemini CLI loads the `wire` MCP server.
   - **If it doesn't appear:** Make sure you did **not** paste the `# Claude Code` lines or `# Gemini CLI` comment line into the JSON file (JSON files don't allow `#` comments).

3. **For Claude Code:**
   - Open a terminal and paste **only the `claude mcp add ...` command** (without the `# Claude Code` line), then press Enter.
   - **Expected result:** Claude Code registers `wire` over HTTP using your key.
   - **If it doesn't appear:** Make sure `http://127.0.0.1:55555/mcp/d/wire-test` has no extra spaces or missing quotes around `"Authorization: Bearer wire_..."`.

### Option D (Bonus): Connect **Cursor / Windsurf**

1. In **`Connect your AI`**, click the tab **`Cursor / Windsurf`**.
2. Click **`Copy`** (toast says **`Config copied`**).
3. Paste the JSON into **`~/.cursor/mcp.json`** (for Cursor) or your Windsurf MCP config file, save it, and reload the editor.
4. **Expected result:** Cursor/Windsurf shows `wire` and its tools (`read_file`, `write_file`, `edit_file`, `list_dir`, etc.).

---

## Phase 6: Run One Safe End-to-End Test Edit & Verify on Disk

This creates a tiny file called `hello.txt`, edits one word, approves it in `wire`, checks it on your hard drive, and undoes it safely.

1. **Create `hello.txt` in your `wire-test` folder.**
   - Open your `wire-test` folder on your computer.
   - Create a plain-text file named `hello.txt` containing the word `apple` and save it.
   - **What should appear:** A file named `hello.txt` sitting inside `wire-test` with `apple` inside.

2. **Double-check `wire` is in `Guarded` mode.**
   - Look at the top bar of `wire`: **`Guarded`** should be highlighted, and it should say **`ONLINE`** (not **`LOCKED`**).

3. **Ask your connected AI to read and edit `hello.txt`.**
   - Send this exact prompt to your AI:
     > *"Use wire to list the files in the folder, read `hello.txt`, and edit `hello.txt` to change `apple` to `banana`."*
   - **What should appear in `wire`:**
     - On **`Dashboard`**, under **`Live Activity`**, you see green rows for `list_dir` and `read_file`.
     - As soon as the AI tries to run `edit_file`, **an approval card slides open at the top of `wire`**.
     - The bell icon in the top-right corner gets a **`1`** badge.
     - The window/tab title changes to **`(1) Approval needed, wire`**.
     - The approval card shows:
       - Heading: **`Edit hello.txt (1 replacement(s))`**
       - Subtext: **`hello.txt with edit_file in d/wire-test`**
       - A **diff** preview showing **`− apple`** and **`+ banana`**
       - Two buttons: **`Deny`** and **`Approve`**
       - A countdown bar at the bottom: **`Denied automatically in 60s`**
   - **If the approval card doesn't appear:**
     - Check if the 60-second timer expired (if so, ask the AI again and watch the bell icon).
     - Check if **`Turbo`** was accidentally selected instead of **`Guarded`** — if so, the edit ran right away. Switch back to **`Guarded`**.
     - If nothing appeared in **`Live Activity`** at all, your AI didn't call `wire` — jump to Phase 7.

4. **Approve the edit.**
   - Click **`Approve`** (top-right of the approval card).
   - **What should appear:** A toast says **`Approved`**, the approval card closes, the bell badge disappears, and **`Live Activity`** adds an **`EDIT`** row for `hello.txt` with **`+1 −1`** and an **`Undo`** button.
   - **If it doesn't appear:** If the countdown hit `0`, you will see **`approval request not found or already resolved`**. Ask the AI to make the edit again and click **`Approve`** before time runs out.

5. **Verify the file actually changed on disk.**
   - Open `hello.txt` inside your `wire-test` folder (in Notepad / Text Editor / file manager).
   - **What should appear:** The word inside `hello.txt` is now **`banana`** (not `apple`).
   - **If it still says `apple`:** Check that you opened the **same** `hello.txt` path shown on the **`Repo Jails`** card for `wire-test`, and check whether `hello.txt` is marked read-only by your OS.

6. **Test the Safety Net (`Time-Travel Undo`).**
   - In the left sidebar under **Platform**, click **`Time-Travel Undo`**.
   - **What should appear:** A row labeled **`EDIT`** for **`hello.txt`** (`edit_file in d/wire-test`) with a **`Restore`** button.
   - Click **`Restore`**.
   - **What should appear:** A toast says **`Earlier version restored`**.
   - Re-open `hello.txt` on your computer — it should be back to **`apple`**.

7. *(Optional)* **Verify the `Setup Guide` checklist.**
   - Click **`Setup Guide`** in the left sidebar.
   - **What should appear:** All 4 steps show green checkmarks and the pill **`Done`**:
     - `Choose a folder` — **`Done`**
     - `Create a key` — **`Done`**
     - `Connect your AI` — **`Done`**
     - `Turn on safety` — **`Done`**

---

## Phase 7: Fix the Most Common Failures

| Problem / Exact Message | What It Means | Exact Fix |
| --- | --- | --- |
| **`Can't reach the wire daemon`** / red **`OFFLINE`** | `wire` isn't running or crashed. | Re-open the `wire` desktop app (or run `wire start` in a terminal). Run `wire doctor` to see if ports `5555` or `55555` are blocked by another app. |
| **`Panic Lock is on`** / **`LOCKED`** / **`panic lock active; unlock in wire dashboard`** | The kill-switch is blocking every AI request. | Click **`Unlock wire`** on the red banner, OR click **`UNLOCK WIRE`** at the bottom-left of the sidebar, OR flip **`Panic Lock`** off in **`Settings`**. |
| **`missing API key`** or **`invalid, expired, revoked, or out-of-scope API key`** | Your AI sent no key, a typo, a revoked/expired key, or a key locked to a different folder. | Open **`API Keys`**, verify the key isn't `Revoked`/`Expired` and **`Can use`** matches your folder (`Only wire-test` or `Everything`). Create a new key if unsure and update your AI config. |
| **`unknown route '/mcp/d/...'`** | The short name at the end of your URL doesn't match any folder in **`Repo Jails`**. | Open **`Repo Jails`**, check the exact title on the card (e.g., `wire-test`), and copy the URL again using **`Copy endpoint`** or **`Connect your AI`** → **`Copy`**. |
| **`Read-only`** / AI cannot edit files | The folder is locked to look-only. | Open **`Repo Jails`**, find your folder card, and turn the **`Read-only`** switch **OFF**. The pill must change to **`Can edit`**. |
| **`access blocked in strict mode for sensitive path`** | You asked the AI to touch a secret file (like `.env`, `*.pem`, `*.key`, `id_rsa`, `credentials.json`, `.ssh/`). | Don't test on secret files — use `hello.txt`. (Only turn **`Hide secrets`** off on a folder if you truly trust it.) |
| **`path escapes allowed workspace root`** | The AI tried to open a file outside the jailed folder (or followed a shortcut/symlink pointing outside). | Keep your test file inside the exact folder shown on the **`Repo Jails`** card. |
| **Diff not applied / `Timed out` / `action denied by user in wire dashboard`** | In **`Guarded`** mode, the 60-second timer ran out, or **`Deny`** was clicked. | Ask the AI again, watch the bell icon in the top-right corner, and click **`Approve`** before **`Denied automatically in <N>s`** reaches zero. |
| **`old_str not found in ...`** | The AI tried to replace text that doesn't match the file letter-for-letter. | Ask the AI to call `read_file` on `hello.txt` first, then run `edit_file` again. |
| **`Tool not installed`** on **`Tunnels`** | `cloudflared` or `ngrok` isn't installed on your computer. | Follow the yellow hint box inside **`Tunnels`**, install `cloudflared` (or `ngrok`), restart `wire`, then click **`Cloudflare quick`** → **`Apply`**. |
| **`Folder picker unavailable here — type the path manually`** | `wire` couldn't launch a graphical folder chooser (common on headless Linux). | Type or paste the full folder path directly into **`Folder path`** and click **`Add folder`**. |
| **`cross-origin admin request rejected`** | A browser page from another address tried to call `wire`'s admin buttons (a CORS safety block). | Open the dashboard strictly at `http://127.0.0.1:5555/` or `http://localhost:5555/` (or inside the **`wire — Direct OS Control`** window). |
| **Closing the window didn't stop `wire`** | That's on purpose — clicking **`X`** hides it to the system tray. | Click the `wire` icon near your clock to re-open, or right-click it and choose **`Quit wire`** to stop everything. |
| **Need to test `wire` without an AI app** | Verifies `wire` itself responds with its tool list. | On **`Tunnels`** → **`Connect your AI`**, click the **`cURL`** tab → click **`Copy`** → run it in a terminal. If it returns JSON listing tools (`read_file`, `edit_file`, etc.), `wire` is working properly. |

---

## Items Not Verifiable From This Codebase (Fill In / Confirm)

1. **Exact button & menu labels inside third-party AI apps:**
   - **Claude.ai (Web & Mobile):** `wire`'s own instructions say *`Settings → Connectors → Add Custom Connector`*. The live Anthropic UI labels (such as the Save/Connect button text or whether it wants the `Bearer ` prefix stripped) cannot be verified from this repo.
   - **ChatGPT (Web):** `wire`'s own instructions say *`Plugins → + Add Custom MCP Server`*. The live OpenAI UI labels (e.g., Connectors / Apps / Developer Mode depending on plan) cannot be verified from this repo.
   - **Cursor & Windsurf:** Live menu names for opening or reloading `~/.cursor/mcp.json` or Windsurf's MCP config file cannot be verified from this repo.
   - **Gemini CLI:** Exact startup/confirmation prompts when loading `~/.gemini/settings.json` cannot be verified from this repo.
   - **Gemini Web (`gemini.google.com`):** There is **no** setup tab, URL format, or connector guide for Gemini Web anywhere in this repo.
2. **OS-native dialogs & external installers:**
   - Exact confirmation button labels inside Linux GTK / Windows Explorer inside **`Select Project Folder for wire`** (depends on OS/desktop environment).
   - Exact prompts shown when installing `cloudflared` or `ngrok` via `winget` / `brew` / downloaders.
3. **Browser extension:** None exists in this repository (`wire` runs purely as a native app + local HTTP server + tunnel).
4. **Docs mismatch note:** `README.md` and `site/index.html` still describe the desktop app as `eframe`/`egui`, while the actual code in `crates/wire-gui/src/lib.rs` opens `dashboard.html` in a `tao` + `wry` WebView window.
