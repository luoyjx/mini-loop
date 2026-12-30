# Start the Router at Mac login

The default [Mac setup](../apple/README.md#connect-to-the-router) runs for the current login only. Choose login startup when this Mac should resume its workspace after you sign in and restart the Router if the process exits. Closing the app leaves the Router running. [Apple’s guide to per-user launch agents](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingLaunchdJobs.html) explains the login lifecycle.

## Enable login startup

Use Terminal in your regular Mac desktop session, without `sudo`. Run these commands from the checkout you plan to keep. Use Node 22.24 or 22.12. The installer detects whether the built-in SQLite module needs its experimental flag.

1. Finish pending requests. If you started this checkout with `apple/scripts/router.sh start`, run `apple/scripts/router.sh stop` first. If you started the foreground service, stop it in its terminal. The workspace allows one writer.
2. Run `node proactive-router/launchd.mjs install`. This explicitly opts in, creates the per-user property list and asks macOS to load it now. If macOS requests permission, check **System Settings → General → Login Items & Extensions**.
3. Run `node proactive-router/launchd.mjs status` to check the installed file and macOS registration. After startup, run `apple/scripts/router.sh status` to check authenticated workspace readiness.
4. Open **Window → Connect to Router… → This Mac** in Proactive.

The agent runs the checkout’s `service.mjs` with the absolute Node executable selected at installation, the normal private workspace under `~/Library/Application Support/dev.miniloop.proactive/Router` and the normal loopback endpoint at `http://127.0.0.1:48762`. The setup command accepts no endpoint, workspace, source, credential or environment override. Keys, access tokens and file grants stay out of the property list. Previously enabled models, watches and schedules remain configured in the workspace.

## Stop or update

Run `node proactive-router/launchd.mjs remove` to unload this agent and remove its login file. The command preserves the workspace, messages, grants and settings. Removing the job with the current-login shell script alone leaves the login file installed.

Before moving the checkout or replacing Node, remove login startup. Reinstall from the desired checkout and check readiness again. If only the Node version changed, the new Node executable can still remove a matching file from the original checkout. An installed but unloaded file can be loaded again with `install`.

## Conflicts and recovery

- The login agent and the current-session script share `dev.miniloop.proactive.router`. A loaded session job, another checkout’s job or an unrecognized registration blocks installation and removal. Stop only the job you started. If the owner is unclear, leave it running and inspect its registration before making changes.
- The installer creates `~/Library/LaunchAgents/dev.miniloop.proactive.router.plist` with mode 0600. It refuses to overwrite edited files or follow symlinks. If a file cannot be verified, check its ownership and the original checkout. No job is unloaded on an ownership mismatch.
- A successful registration confirms that macOS accepted the job. Check service readiness separately. The agent uses `KeepAlive` with a 30-second throttle interval. If the process repeatedly exits, remove login startup and run `node proactive-router/service.mjs` in the foreground to diagnose the private directory, SQLite support or port conflict. Node 22.12 requires `node --experimental-sqlite proactive-router/service.mjs`.
- A sleeping or powered-off Mac cannot deliver on time. The per-user agent stops at logout. On the next start the Router checks overdue work. Login startup does not enable a public listener, configure HTTPS, wake the Mac or provide operating-system notifications.

## Validation

Run `node --test --test-concurrency=1 proactive-router/launchd.test.mjs` under a regular user account. Tests use a temporary home and a simulated service registry. On macOS they also use `plutil` to lint and decode the generated file. They never register, stop or replace a real job. Actual macOS login, permissions, crash restart and logout behavior require a separate opt-in machine check.
