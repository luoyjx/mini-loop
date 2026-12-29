globalThis.proactiveSample = {
  "version": 1,
  "revision": 1,
  "workspace": "Northstar",
  "sandbox": true,
  "connectors": [
    {
      "id": "slack",
      "name": "Slack",
      "scope": "Read launch channels and post reviewed updates",
      "enabled": true
    },
    {
      "id": "linear",
      "name": "Linear",
      "scope": "Read issues and milestones in Engineering",
      "enabled": true
    },
    {
      "id": "github",
      "name": "GitHub",
      "scope": "Read pull requests and checks in northstar/web",
      "enabled": true
    },
    {
      "id": "gmail",
      "name": "Gmail",
      "scope": "Read renewal threads and send reviewed replies",
      "enabled": true
    },
    {
      "id": "calendar",
      "name": "Google Calendar",
      "scope": "Read event details and attendee availability",
      "enabled": true
    },
    {
      "id": "drive",
      "name": "Google Drive",
      "scope": "Read files in the shared Sales folder",
      "enabled": true
    }
  ],
  "workflows": [
    {
      "id": "release",
      "name": "Release watch",
      "description": "Flag blockers before a launch and draft a channel update.",
      "enabled": true,
      "connectorIDs": [
        "linear",
        "github",
        "slack"
      ]
    },
    {
      "id": "renewals",
      "name": "Account renewals",
      "description": "Match renewal requests to signed terms and prepare a reply.",
      "enabled": true,
      "connectorIDs": [
        "gmail",
        "drive"
      ]
    },
    {
      "id": "meetings",
      "name": "Meeting prep",
      "description": "Surface agenda changes and pull in the latest documents.",
      "enabled": true,
      "connectorIDs": [
        "calendar",
        "drive"
      ]
    },
    {
      "id": "reviews",
      "name": "Code review",
      "description": "Watch open pull requests for missing reviews or failing checks.",
      "enabled": true,
      "connectorIDs": [
        "github",
        "linear"
      ]
    }
  ],
  "threads": [
    {
      "id": "launch",
      "workflowID": "release",
      "title": "Launch date at risk",
      "summary": "Friday’s launch is blocked by a checkout failure. Priya has a fix in review, but the last check failed. I drafted a heads-up for the launch team.",
      "stamp": "9:41 AM",
      "reason": "A release blocker reopened within 48 hours of launch. The launch channel still shows Friday as on track.",
      "status": "review",
      "sources": [
        {
          "id": "eng",
          "connectorID": "linear",
          "title": "ENG-482 · Checkout timeout",
          "stamp": "9:26 AM",
          "excerpt": "Priya Shah reopened ENG-482 and marked it as a launch blocker. Some customers see a timeout after confirming payment."
        },
        {
          "id": "pr",
          "connectorID": "github",
          "title": "PR #284 · Retry checkout",
          "stamp": "9:34 AM",
          "excerpt": "The checkout integration test failed on the latest commit. Priya requested a review from Jordan."
        },
        {
          "id": "channel",
          "connectorID": "slack",
          "title": "#launch-team · Alex Kim",
          "stamp": "9:38 AM",
          "excerpt": "Are we still on for Friday? I’ll share the final status with Customer Success at noon PT."
        }
      ],
      "action": {
        "connectorID": "slack",
        "verb": "Post update",
        "destination": "#launch-team",
        "body": "Quick update on Friday’s launch — we’re tracking a checkout timeout (ENG-482). Priya has a fix in review. Please hold the announcement until the checks pass. Can we regroup at 11 AM PT?"
      },
      "messages": []
    },
    {
      "id": "renewal",
      "workflowID": "renewals",
      "title": "Acme renewal terms",
      "summary": "Jordan asked about the renewal rate. The signed order form keeps it at $2,400 per month. I drafted a reply with the effective date.",
      "stamp": "9:18 AM",
      "reason": "A customer requested confirmation before their finance review today.",
      "status": "review",
      "sources": [
        {
          "id": "email",
          "connectorID": "gmail",
          "title": "Jordan Lee · Renewal pricing",
          "stamp": "9:12 AM",
          "excerpt": "Can you confirm our monthly fee and the date the new term starts? Finance is reviewing the budget today."
        },
        {
          "id": "terms",
          "connectorID": "drive",
          "title": "Acme · Signed order form",
          "stamp": "Yesterday",
          "excerpt": "Renewal term starts July 1. Monthly subscription fee is $2,400. Taxes are billed separately."
        }
      ],
      "action": {
        "connectorID": "gmail",
        "verb": "Send reply",
        "destination": "jordan@acme.example",
        "body": "Hi Jordan,\n\nYour renewal starts July 1 at the current rate of $2,400 per month, plus applicable taxes. Let me know if finance needs anything else."
      },
      "messages": []
    },
    {
      "id": "sync",
      "workflowID": "meetings",
      "title": "Board meeting moved up",
      "summary": "The board meeting now starts at 1 PM PT. The latest deck includes the updated revenue forecast on slide 8.",
      "stamp": "8:52 AM",
      "reason": "The organizer moved the start time by an hour and replaced the deck.",
      "status": "active",
      "sources": [
        {
          "id": "event",
          "connectorID": "calendar",
          "title": "Board meeting · 1–2 PM PT",
          "stamp": "8:42 AM",
          "excerpt": "Taylor moved the start from 2 PM to 1 PM PT. Meeting room and attendees are unchanged."
        },
        {
          "id": "deck",
          "connectorID": "drive",
          "title": "Board deck · Q2",
          "stamp": "8:51 AM",
          "excerpt": "Slide 8 now includes expansion revenue. Sam will present the forecast after the product demo."
        }
      ],
      "messages": []
    },
    {
      "id": "auth",
      "workflowID": "reviews",
      "title": "SSO fix ready for review",
      "summary": "All six checks passed on PR #279. The security team still needs to review the change before it can merge.",
      "stamp": "8:15 AM",
      "reason": "A pull request you follow passed CI after two failed runs.",
      "status": "active",
      "sources": [
        {
          "id": "checks",
          "connectorID": "github",
          "title": "PR #279 · Enterprise SSO",
          "stamp": "8:14 AM",
          "excerpt": "All six checks passed. The required review from the security team is pending."
        },
        {
          "id": "task",
          "connectorID": "linear",
          "title": "ENG-473 · SSO rollout",
          "stamp": "Yesterday",
          "excerpt": "Enable single sign-on for enterprise customers once review is complete."
        }
      ],
      "messages": []
    },
    {
      "id": "pipeline",
      "workflowID": "meetings",
      "title": "Pipeline notes updated",
      "summary": "The sales team added three accounts to the weekly forecast. Next review is Thursday at 10 AM PT.",
      "stamp": "Yesterday",
      "reason": "The pipeline sheet changed before your weekly review.",
      "status": "done",
      "sources": [
        {
          "id": "notes",
          "connectorID": "drive",
          "title": "Sales forecast · West",
          "stamp": "Yesterday",
          "excerpt": "Three new opportunities are now in the forecast. Rina owns follow-up for each account."
        }
      ],
      "messages": [
        {
          "id": "r1",
          "role": "receipt",
          "text": "Review complete. No changes were made to the forecast."
        }
      ]
    }
  ],
  "assistant": {
    "messages": [
      {
        "id": "start-watch",
        "role": "user",
        "text": "Keep an eye on Friday’s launch. Let me know if anything puts the date at risk.",
        "stamp": "9:02 AM"
      },
      {
        "id": "watching",
        "role": "router",
        "text": "I’ll watch the release checks and #launch-team. I’ll only interrupt if something needs your attention.",
        "stamp": "9:02 AM"
      },
      {
        "id": "offer-launch",
        "role": "alert",
        "threadID": "launch",
        "offer": "pending",
        "text": "Friday’s launch is at risk. The checkout issue reopened and the latest fix failed a test. Alex needs an update by noon PT. Want me to put together a release brief?",
        "stamp": "9:41 AM"
      }
    ],
    "jobs": [],
    "reminders": []
  }
}
