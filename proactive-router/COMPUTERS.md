# Remote computers in Proactive 0.11.0

Use **Remote computer** in a connected bot to open a cloud PC, use a remote browser or view a VNC display. The operator supplies the destinations. The device and bot must both be allowed to reach the selected computer. This feature is off until a catalog exists. It does not create a cloud machine, expose the Router Mac's desktop or consume model tokens.

## Choose the connection

| Destination | What opens | Who ends the session |
| --- | --- | --- |
| Cloud computer or remote browser with an HTTPS portal | The exact provider URL in the system browser. Sign in on that site and pick the assigned workspace. | End the session with the provider. Closing Proactive or revoking a Router grant cannot terminate an external login. |
| Managed VNC display, including a cloud VM or an isolated browser desktop | A live screen inside Proactive. **View screen** is the default. To control it, choose **Control** on the phone page or **Allow clicks and typing** in the Apple app before connecting. | Use **Disconnect**. The Router also closes the viewer on revocation, expiry, configuration changes or restart. The remote OS may stay signed in. |

From the bot, open the clock menu or **Task details** and choose **Remote computer**. On the web, choose the destination, **Check access**, then **Open in browser** for an external site. On Apple, **Open in browser** verifies the URL before handoff. A hosted VNC portal may also be registered as a web destination. Provider features, including mobile support, depend on the selected service.

For VNC, tap or click the display after enabling control. Select right click or scrolling for the next gesture. Send short text or individual navigation keys from the viewer. **Actual size** on the phone page allows panning around a large screen. Manual input can change files or trigger actions on the entire remote desktop. Treat control as privileged access. Avoid typing credentials into this viewer. If a connection drops mid-action, inspect the display before repeating anything.

## Configure the Router host

Start with [the connected workspace](README.md#run-the-connected-workspace). For a phone or another computer, use its [trusted HTTPS listener](README.md#connection-and-data-boundary). The static LAN demo has no access to this feature. Use Node 22.24, or add `--experimental-sqlite` after `node` for Node 22.12. Start the updated service once after upgrading the code.

Store `computers.json` as a private, owner-only regular file (0600) under `~/Library/Application Support/dev.miniloop.proactive/Router` or the directory specified with `--data` (0700). Use only entries for existing services you administer or have permission to use. The following rows illustrate the supported formats. Replace the example hosts. Remove unused rows. The initial bot ID is `proactive`.

```json
[
  {
    "id": "office",
    "label": "Office PC",
    "kind": "desktop",
    "url": "https://windows.cloud.microsoft/",
    "bots": ["proactive"]
  },
  {
    "id": "research",
    "label": "Research browser",
    "kind": "browser",
    "url": "https://browser.example.org/",
    "bots": ["proactive"]
  },
  {
    "id": "studio",
    "label": "Studio",
    "kind": "vnc",
    "tls": {"host": "display.example.org", "port": 6590},
    "control": true,
    "bots": ["proactive"]
  },
  {
    "id": "reports",
    "label": "Reports VM",
    "kind": "desktop",
    "socket": "reports.sock",
    "bots": ["proactive"]
  }
]
```

- Each row uses one transport. The kind describes the destination. Any kind can use a protected display or a portal. Each display endpoint, ID and label must be unique. Use lowercase IDs starting with a letter, followed by letters, digits, hyphens or underscores, up to 48 characters. Give each label up to 64 letters, numbers, spaces or the characters `._()-`. The catalog allows up to 32 entries.
- Omit `bots` only for a destination intended for all bots. The operator's owner credential can open all entries in their allowed bots. It can control only displays with `control: true`. Changing a row invalidates outstanding reviews for that destination. Keep IDs stable and use a fresh ID for a different machine. Existing grants refer to the ID.
- Use a canonical HTTPS login URL, no more than 256 characters. Only DNS hostnames and simple paths are supported. Keep secrets out of URLs, labels and bot names. No usernames, query strings or fragments. Users who can see the entry can learn the URL. The provider must enforce access independently. The Router never reads provider cookies or hosts a proxy for the portal.
- The catalog reloads automatically. A missing or malformed catalog disables computer access. Replace the file atomically to avoid interrupting live sessions. A changed display configuration ends affected connections. Removing a destination prevents future launches through Proactive.
- [Windows 365](https://learn.microsoft.com/en-us/windows-365/end-user-access-cloud-pc) documents that its browser launch option is unavailable on mobile devices. For phone use, select a compatible service or a managed VNC connection. [Kasm Workspaces](https://www.kasmweb.com/docs/latest/user_guide/launcher.html) and [Apache Guacamole](https://guacamole.apache.org/doc/gug/using-guacamole.html) are examples of separately managed portals. The example names do not indicate deployment or provider certification.

## Connect a protected display

The [RFB viewer](rfb.mjs) speaks a bounded subset of [RFC 6143](https://www.rfc-editor.org/rfc/rfc6143.html). It expects RFB 3.8, true color, 32 bits per pixel, Raw encoding and fixed dimensions up to 4,096 per axis and 8,388,608 pixels total. It requests shared access. The endpoint must already be protected by the transport below. Its inner RFB handshake must advertise only the None security type. A VNC server requiring a password, VeNCrypt, WebSocket or another handshake needs a compatible managed gateway or its authenticated web console. Leave existing authentication enabled. Never publish an unauthenticated RFB listener.

**Cloud VM over mutual TLS.** Use an existing gateway that requires and validates a Router client certificate before forwarding any RFB data to its private display. Configure its DNS name and TLS port, then provide these three regular 0600 files alongside the catalog. For the example ID `studio` they are `studio.ca.pem` (gateway trust chain), `studio.client.pem` (Router client certificate chain) and `studio.key.pem` (matching private key). The Router uses [Node TLS](https://nodejs.org/docs/latest-v22.x/api/tls.html) to verify the server identity with the configured CA and present its client identity. The gateway operator is responsible for enforcing client authentication. Rotating or removing the files ends an active connection. Neither TLS settings nor certificates are sent to clients.

**Private Unix socket.** Use a managed local endpoint such as a [TigerVNC Unix socket](https://tigervnc.org/doc/Xvnc.html) or an existing authenticated local gateway. Only a direct socket owned by the Router user in the private Router directory is accepted. Use a short name ending in `.sock` and a total path length of at most 103 bytes. A symlink or arbitrary host path is rejected. A socket bound on a different machine cannot be reached by naming it locally.

## Issue device access

Run these commands on the Router Mac from the repository root. Use a new file in a private directory, and pass the same `--data` option as the service when using a custom workspace.

```sh
node proactive-router/devices.mjs issue "Work phone" "$HOME/proactive-view.key" \
  --scope chat --days 7 --bots proactive \
  --computers office:open,research:open,studio:view,reports:view
node proactive-router/devices.mjs list
```

The secret is written only to the new file. Transfer it privately to the device's connection form. Remove any spare copy. To enable control on one device, issue a separate grant with `--computers studio:control` and revoke the superseded grant using `node proactive-router/devices.mjs revoke DEVICE_ID`. A viewer cannot promote its current session. Both catalog and device must allow control, followed by the person's explicit choice at connection time.

Existing chat grants have no computer privileges. Read and worker credentials cannot receive computer grants. A chat credential retains ordinary chat privileges, including possible model usage and watches. Task rights such as `dispatch` and `cloud` are independent. Never issue the owner credential to another device.

## Lifecycle and verification

The Router publishes authorized entries under `execution.computers`. The separate authenticated `POST /v1/computers` accepts `connect`, `frame`, `input` or `close`. A connect request identifies the displayed target, version, workspace, bot and mode. A managed display receives an opaque session ID. All further requests recheck the device, bot and live session. Inputs are never automatically retried. External URLs go through a separate confirmation and never enter RFB.

At most four viewers can be live per Router, one per device credential and one controller per target. A viewer lasts at most 15 minutes. The 45-second idle timeout measures time without a request, including frame polls. A live but untouched viewer therefore remains connected until the absolute limit. Foreground clients clear the display when disconnecting, switching bots or losing access. Hiding the phone page, leaving iOS or hiding the Mac app also requests a disconnect. A crashed client can take up to the idle timeout to release its slot.

Frames and input are transient. The Router sends a PNG for a changed display and HTTP 204 for an unchanged poll. The clients accept one frame at a time. Text is limited to 120 printable ASCII characters per action. Clipboard sync, file transfer, dragging and keyboard shortcuts with modifiers are outside this version. Neither model responses nor task workers have access to viewer controls.

Run `node --test --test-concurrency=1 proactive-router/computers.test.mjs proactive-router/rfb.test.mjs docs/proactive/phone-computer.test.js` for the isolated checks. See the [verification record and screenshots](../docs/audits/proactive-computers-2026-12-31.md) before deploying.
