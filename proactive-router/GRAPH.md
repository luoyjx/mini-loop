# Outlook mail for connected Proactive tasks

The optional [Graph connector](graph-mail.mjs) sends one reviewed plain-text email to one address. The Router host holds the mailbox permission, including when a remote worker prepared the text. Clients and workers never receive the Microsoft credential. A draft in the conversation stays in the Router workspace until an authorized user chooses **Send once**.

## Connect one mailbox

Use an organization-approved Microsoft Entra app for the public Microsoft cloud. The [device authorization flow](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code) requires a [public client registration](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration#enable-public-client-flow). Use the organization's tenant ID and the application's client ID. Enable public client flows for that app and grant only the following delegated Microsoft Graph permissions. Follow the organization's consent process. A tenant can prohibit device sign-in.

| Permission | Use |
| --- | --- |
| `User.Read` | [Read the signed-in user's primary mail address](https://learn.microsoft.com/en-us/graph/api/user-get?view=graph-rest-1.0) to verify the selected sender. |
| `Mail.ReadWrite` | [Create a draft](https://learn.microsoft.com/en-us/graph/api/user-post-messages?view=graph-rest-1.0) and [check the original message](https://learn.microsoft.com/en-us/graph/api/message-get?view=graph-rest-1.0). This scope grants broader mailbox access than the connector uses. |
| `Mail.Send` | [Send that draft](https://learn.microsoft.com/en-us/graph/api/message-send?view=graph-rest-1.0) after the one-time decision. |

Run the following on the Router host in a private interactive terminal with Node 22.24. Replace the sample IDs and mailbox. Add `--data /absolute/private-directory` if using a separate Router workspace. With Node 22.12, add `--experimental-sqlite` after `node`.

```sh
node proactive-router/graph-mail-login.mjs \
  --client-id 11111111-1111-1111-1111-111111111111 \
  --tenant 22222222-2222-2222-2222-222222222222 \
  --from alex@example.com
```

Enter the temporary user code from **your own terminal** on the Microsoft sign-in page. Verify the app, permissions and mailbox before consenting. Never share the code or enter credentials in chat. The CLI accepts a tenant UUID or `organizations`, `consumers`, or `common` if supported by the registration. It requires the primary mailbox returned by Graph. Aliases and delegated sending through someone else's mailbox are unsupported.

The CLI verifies the account before replacing `graph-mail.json` in the [private Router directory](README.md#connection-and-data-boundary). The file contains a bearer access token in plaintext, the sender and an expiry. It must be a regular private file owned by the current user, mode 0600. Keep it out of source control, shared folders and logs. The sign-in flow never requests offline access or saves a refresh token. Renew by running the same command again. New decisions stop 30 seconds before the reported expiry. Renewing a token invalidates existing send previews. For a previously submitted request, **Check receipt** can use a renewed grant for the same mailbox.

An operator-managed deployment can instead provision that private file through its own secret management system. The JSON keys are `from` and `token`, with optional integer `expiresAt` in Unix seconds. A token without local expiry metadata can still expire or be revoked by Microsoft. A client secret or app-only token cannot substitute for delegated consent.

Remove `graph-mail.json` to disable future use on that Router. Revoke upstream application consent separately if needed. Removing access cannot recall an in-flight request, a sent message or a draft already created in Outlook.

## What a decision does

1. Create an email task, start the selected host, and review the result in the original Bot. Edit the draft or keep it in chat. The worker only prepares text.
2. From a device with mail permission, choose **Review email**. Verify the exact sender, recipient, subject and body. The decision belongs to the reviewing device and expires after five minutes. An edit invalidates the decision.
3. **Send once** authorizes the Router to verify the mailbox, create one Outlook draft and submit that draft. It checks the account, live grant, draft ID, change key, addresses, text and absence of attachments. It records the [immutable ID](https://learn.microsoft.com/en-us/graph/outlook-immutable-id) before submitting the send. A block before submission can leave an unsent Outlook draft.
4. **Accepted by Outlook** means Graph returned HTTP 202. **Check receipt** reads the account address, [Sent Items folder ID](https://learn.microsoft.com/en-us/graph/api/resources/mailfolder?view=graph-rest-1.0) and only that original message. A matching sent copy confirms the mailbox record. It provides no evidence of recipient delivery.

If the connection drops after submission, check the original receipt before taking further action. Graph can take time to publish the sent copy. A missing item, changed content, unavailable permission or different account leaves the outcome unresolved. No check resends the message. The connector does not enumerate the inbox. If the immutable ID could not be recorded, inspect the mailbox directly.

Keep the mailbox draft untouched during submission. Graph documents no atomic conditional send for a particular draft version. A concurrent Outlook edit between the final read and the send can escape the comparison. Text verification normalizes CRLF and permits one Graph-added final newline. Unexpected transformations block the send or prevent a positive match.

## Verification boundary

Run `node --test --test-concurrency=1 proactive-router/graph-mail*.test.mjs` from the repository root. Fixtures use injected responses and a local HTTP server. They exercise OAuth polling, account mismatch, revocation, storage, exact draft comparison, the empty send POST and read-only recovery. They do not authenticate against Microsoft or send real mail. Public Graph v1.0 and Microsoft identity documentation reviewed 2026-12-31.
