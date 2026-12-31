// In-memory sample for dispatch.html only. No Router, provider, or OS integration.
const DispatchStudy = (() => {
  const sample = {
    from: 'alex@example.com',
    to: 'maya@example.org',
    subject: 'Atlas launch date',
    body: 'Hi Maya,\n\nWe’ve moved the Atlas launch to Friday. Does that still work for your team?\n\nAlex'
  };
  const fixtures = {
    standard: 'Full walkthrough',
    offline: 'Mac offline',
    reader: 'View only',
    handoff: 'Mac sign-in required',
    changed: 'Edited on Mac',
    revoked: 'Send access revoked',
    expired: 'Review expired',
    lost: 'Receipt missing'
  };

  function start(scenario = 'standard') {
    if (!Object.hasOwn(fixtures, scenario)) throw new Error('Unknown fixture');
    return {
      scenario, stage: 'proposal', version: 1, revision: 1,
      body: sample.body, review: null, receipt: null
    };
  }

  // Snapshot the action being reviewed. Confirmation is single-use and short-lived.
  function transition(state, action, now = Date.now()) {
    const { stage, scenario, version, revision, body, review } = state;
    if (state.version !== action.version || scenario === 'reader') return state;
    const move = (stage, changes = {}) => ({
      ...state, stage, version: version + 1, review: null, ...changes
    });
    switch (stage + '/' + action.type) {
      case 'proposal/draft':
        return scenario === 'offline' ? state : move('queued');
      case 'proposal/dismiss': return move('dismissed');
      case 'queued/accepted': return move('running');
      case 'queued/stop':
      case 'running/stop': return move('stopping');
      case 'stopping/ack': return move('stopped');
      case 'running/ready': return move('draft');
      case 'draft/keep':
      case 'handoff/keep':
      case 'review/keep':
      case 'expired/keep':
      case 'changed/keep': return move('kept');
      case 'review/edit':
      case 'draft/edit': return move('edit');
      case 'edit/back': return move('draft');
      case 'edit/save': {
        const next = action.body?.trim();
        if (!next || next.length > 1000) return state;
        return move('draft', { body: next, revision: revision + Number(body !== next) });
      }
      case 'draft/review':
        if (scenario === 'handoff' && !state.requested) return move('handoff');
        return makeReview();
      case 'handoff/verified':
      case 'changed/review':
      case 'expired/review': return makeReview();
      case 'review/expire':
      case 'review/send':
        if (now >= review.until) return move('expired');
        if (action.type === 'expire') return state;
        if (scenario === 'revoked') return move('revoked');
        if (scenario === 'changed' && !state.synced) {
          const updated = sample.body.replace('Friday.', 'Friday at 10 AM ET.');
          return move('changed', {
            body: body === updated ? sample.body : updated,
            revision: revision + 1, synced: true, previous: body
          });
        }
        if (review.revision !== revision || review.body !== body) return move('changed');
        return move('sending', { submitted: review });
      case 'sending/ack':
        if (scenario === 'lost') return move('unknown');
        return move('sent', { receipt: 'DEMO-0842' });
      case 'unknown/check': return move('checking');
      case 'checking/found': return move('sent', { receipt: 'DEMO-0842' });
      default: return state;
    }

    function makeReview() {
      const short = scenario === 'expired' && !state.requested;
      const until = now + (short ? 5000 : 60000);
      return move('review', { review: { ...sample, body, revision, until }, requested: true });
    }
  }
  return { fixtures, sample, start, transition };
})();
if (typeof module === 'object') module.exports = DispatchStudy;
