# Calico OS Sign-In Tutorials

Step-by-step guides for connecting **Substack**, **Anki**, and **Spotify** on your Kindle — written for everyday use with zero technical jargon.

> **Before you start:** Make sure your **Kindle** and your **phone** are connected to the **same Wi-Fi network**. When you scan a QR code on your Kindle with your phone's camera, your phone pairs automatically — you won't need to type any addresses or PINs.

---

## 1. Substack (Takes ~20 seconds)

Read your Substack subscriptions and paid newsletters directly on your Kindle. No developer account or API key is needed.

### Option A: Email Sign-In Link *(Recommended — works for every Substack account, including Google/Apple login)*

1. On your Kindle, open **Substack** → **Account** and scan the QR code with your phone camera.
2. On your phone, tap **1. Open Substack Sign-In ↗** and enter your Substack email address so Substack sends you a sign-in email.
3. Open that email on your phone — **do not just tap the orange button!** Instead, copy its link:
   - **iPhone (Apple Mail or Gmail):** Press and **hold** the orange **Sign in to Substack** button, then tap **Copy Link**.
   - **Android (Gmail or Mail):** Press and **hold** the orange **Sign in to Substack** button, then tap **Copy URL** (or **Copy link address**).
   - **Mac / Windows:** Right-click the orange **Sign in to Substack** button, then click **Copy Link Address**.
4. Switch back to the Calico tab on your phone, paste the link into box **2**, and tap **Sign In to Kindle**.
5. Look at your Kindle — your account connects right away and your subscriptions start syncing!

### Option B: Email & Password

1. On the phone sign-in page, tap the **Email & Password** tab.
2. Enter your Substack email and password, then tap **Sign In**.
   - Your password is sent straight to Substack and is **never stored** on your Kindle.
3. If Substack asks for an extra security check, switch back to **Sign in with Email Link** (Option A) — it always works.

### Substack Troubleshooting
- **"Link expired or already used":** Substack email links only work once. If you tapped the button by mistake before copying it, request a fresh sign-in email and press-and-hold to copy the new button link.
- **"That looks like a regular Substack page":** Make sure you copied the orange **Sign in to Substack** button *inside the email*, not `substack.com` from your browser's address bar.

---

## 2. Anki (Takes ~15 seconds)

Sync your existing Anki flashcard decks to your Kindle with FSRS-5 / SM-2 scheduling. No developer account or API key is needed.

### Option A: Sign In with AnkiWeb *(Easiest — syncs all your decks)*

1. On your Kindle, open **Apps → Anki → Setup** and scan the QR code with your phone camera.
2. Make sure the **Sign in with AnkiWeb** tab is selected.
3. Enter the same email and password you use on `ankiweb.net`, Anki Desktop, or AnkiMobile.
4. Tap **Sign In & Sync My Decks** and wait 5–15 seconds while your decks download to your Kindle.
   - Your password is used once to sign in and is **never stored** on your Kindle.

### Option B: Upload a `.apkg` Deck File *(No AnkiWeb account needed)*

1. On the phone sign-in page, tap the **Import .apkg Deck File** tab.
2. Tap **Choose an .apkg Deck File**, select any `.apkg` file (up to 64 MB), and tap **Import Deck to Kindle**.

**Where to get a `.apkg` file:**
- **Anki Desktop (Mac / Windows):** Click the gear icon next to a deck → **Export** → choose **Anki Deck Package (.apkg)** → click **Export**.
- **Free Shared Decks (Phone):** Visit [ankiweb.net/shared/decks](https://ankiweb.net/shared/decks), download a deck, then choose it from your phone's **Files / Downloads** folder.
- **AnkiMobile (iPhone / iPad):** Swipe left on a deck → **Export** → save to Files.

### Anki Troubleshooting
- **"Invalid email or password":** Confirm your login works at `ankiweb.net`. Remember AnkiWeb uses your **email address**, not a username.
- **Want live desktop Wi-Fi sync?** Power users running the desktop AnkiConnect add-on can open **Advanced: Sync with Desktop Anki over Wi-Fi** at the bottom of the phone page.

---

## 3. Spotify (60-second One-Time Setup, Then 1 Tap Forever)

Control Spotify playback, browse your playlists, queue tracks, and read synced lyrics on your Kindle.

> **Good to know:**
> - Spotify requires every third-party player to use a free **Spotify App ID** before signing in. You only set this up **once** — after that, your Kindle remembers it and signing in is a single tap (**Continue with Spotify →**).
> - Controlling playback (Play / Pause / Next / Volume / Device switching) requires **Spotify Premium** (Spotify's own rule for all third-party remotes).
> - Because your Kindle doesn't have a built-in Spotify audio engine, start playback on your phone, laptop, or smart speaker — your Kindle becomes a calm E-Ink remote and lyrics display for it.

### Step-by-Step Setup (60 seconds, one time only)

1. On your Kindle, open **Apps → Spotify → Setup** and scan the QR code with your phone camera.
2. **Step 1 on your phone:** Tap **Copy** next to the Callback URL:
   ```text
   https://sampich.com/calico-spotify/callback/
   ```
3. **Step 2 on your phone:** Tap **Open Spotify Developer Dashboard ↗** (opens `developer.spotify.com/dashboard`) and log in with your regular Spotify account.
4. Tap **Create app** and fill out just 4 fields:
   - **App name:** `Calico Kindle` *(any name is fine)*
   - **App description:** `Kindle music remote`
   - **Redirect URIs:** Paste `https://sampich.com/calico-spotify/callback/` and **tap the Add button** *(important: make sure the trailing `/` is included and you tap **Add** before saving!)*.
   - **Which API/SDKs are you planning to use?** Check **Web API**.
   - Check the Developer Terms checkbox and tap **Save**.
5. On your new app's page, tap **Settings** (top-right).
6. Copy the **Client ID** (a 32-character code of letters and numbers).
   - *You do **not** need Client Secret — leave it hidden.*
7. **Step 3 on your phone:** Switch back to the Calico tab, paste that 32-character code into **Spotify App ID**, and tap **Continue with Spotify →**.
8. Tap **Agree** on Spotify's approval page. You'll bounce straight back to your Kindle and your Spotify library will appear!

### Adding Another Person to Your Spotify App (Optional)

Free personal Spotify apps allow up to **5 users**. If a friend or second account wants to use the same Spotify App ID:
1. Open your app on `developer.spotify.com/dashboard`.
2. Go to **Settings → User Management**.
3. Add their name and the email address linked to their Spotify account, then tap **Add user**.

### Spotify Troubleshooting
- **"INVALID_CLIENT: Invalid redirect URI":** In your Spotify app's **Settings → Redirect URIs**, make sure `https://sampich.com/calico-spotify/callback/` is listed *exact character-for-character* (including `https://` and the trailing `/`), and that you tapped **Add** and **Save**.
- **"User not registered in the Developer Dashboard":** Make sure you're logging in with the same Spotify account that created the app (or add the account under **Settings → User Management**).
- **"No active playback device":** Open Spotify on your phone, computer, or speaker and play a song for 1 second so Spotify wakes up the device, then tap **Devices** on your Kindle.
- **"Premium required" when tapping Play/Pause:** Spotify only allows third-party apps to control playback on Spotify Premium accounts.

---

## General Wi-Fi & Pairing Tips

- **Phone says "Could not reach your Kindle":** Check that your phone isn't on cellular data or a Guest Wi-Fi network that isolates devices. Both devices must be on the same home Wi-Fi.
- **Asked for a 4-digit PIN:** If you typed the address manually instead of scanning the QR code, enter the 4-digit PIN displayed on your Kindle's screen.
- **Built-in phone guide:** You can view these exact tutorials anytime right on your phone by tapping **Step-by-Step Guide** at the top of any Calico sign-in page (or visiting `/tutorials` on your Kindle's Wi-Fi address).
