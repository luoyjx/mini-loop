import AppKit
import SQLite3
import WebKit
import ProactiveDomain

// Use a throwaway archive and a nonpersistent WebKit session. The production
// app's Application Support directory and the user's browser are never opened.
@main @MainActor
struct LongChatCheck {
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        Task {
            do {
                let page = URL(fileURLWithPath: CommandLine.arguments[1])
                for count in [1_000, 10_000] {
                    try checkStore(count)
                    try await checkWeb(page, count: count)
                }
                try checkNotes()
                exit(EXIT_SUCCESS)
            } catch {
                print("Long chat check failed: \(error)")
                exit(EXIT_FAILURE)
            }
        }
        app.run()
    }

    static func checkStore(_ n: Int) throws {
        let temp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: temp) }
        let db = try BotArchive(directory: temp)
        let id = try db.create(named: "Launch review")
        let draft = "Check the estimate with Maya before Friday"
        try db.saveDraft(draft, for: id)
        var raw: OpaquePointer?
        guard sqlite3_open(temp.appendingPathComponent(BotArchive.filename).path, &raw) == SQLITE_OK else {
            sqlite3_close(raw)
            throw BotError.storage
        }
        defer { sqlite3_close(raw) }
        // Bulk-load equal timestamps outside the timing loop. The default
        // bot owns sequence 1, so Launch review's eleventh message is 12.
        let sql = """
        WITH RECURSIVE list(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM list WHERE i<\(n))
        INSERT INTO messages (bot,is_user,body,sent,note)
        SELECT '\(id)', i%2, CASE WHEN i=11 THEN 'Remember that Maya owns Atlas.'
        WHEN i=13 THEN 'Keep pricing internal until Legal signs off.'
        WHEN i=\(n-1) THEN 'Who owns Atlas?'
        WHEN i=\(n) THEN 'Maya owns Atlas.'
        WHEN i%2=0 THEN 'I’ll keep that in the project notes.'
        ELSE 'Workshop follow-up ' || i || ' for the sales team.' END, 1700000000, (i=11) FROM list
        """
        guard sqlite3_exec(raw, sql, nil, nil, nil) == SQLITE_OK else { throw BotError.storage }
        try db.saveReadingPosition(12, for: id)
        var durations: [Double] = []
        for _ in 0..<5 {
            let start = DispatchTime.now().uptimeNanoseconds
            let store = try BotStore(directory: temp)
            durations.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6)
            guard store.draft == draft, store.current.id == id,
                  store.readingPosition(for: id) == 12, store.messages.count == 41, store.hasLater,
                  store.messages.first?.id == 2, store.messages.contains(where: { $0.id == 12 }) else {
                throw BotError.storage
            }
            store.loadLater()
            guard store.messages.map(\.id) == Array(2...102) else { throw BotError.storage }
        }
        let tail = try db.messagePage(for: id)
        guard let answer = tail.lines.last, let source = answer.source, source.id == 12,
              answer.text == "Maya owns Atlas." else { throw BotError.storage }
        let store = try BotStore(directory: temp)
        store.jumpToLatest()
        guard store.messages == tail.lines, store.readingPosition(for: id) == nil else { throw BotError.storage }
        store.toggleSource(for: answer)
        store.viewInChat(source, from: answer)
        guard let visit = store.sourceVisit, visit.sourceID == source.id, visit.answerID == answer.id,
              store.hasLater, store.messages.count == 41 else { throw BotError.storage }
        // Leaving immediately after a page replacement must not restore the detached page.
        store.flushReadingPosition()
        let atSource = try BotStore(directory: temp)
        guard atSource.readingPosition(for: id) == source.id, atSource.messages == store.messages,
              atSource.sourceVisit == nil, atSource.expandedSourceID == nil, atSource.draft == draft else {
            throw BotError.storage
        }
        store.loadLater()
        guard store.messages.map(\.id) == Array(2...102), store.sourceVisit == visit else { throw BotError.storage }
        store.backToAnswer(visit)
        store.flushReadingPosition()
        let atAnswer = try BotStore(directory: temp)
        guard store.sourceVisit == nil, store.expandedSourceID == answer.id, store.messages == tail.lines,
              atAnswer.readingPosition(for: id) == answer.id, atAnswer.messages == tail.lines,
              atAnswer.draft == draft, atAnswer.expandedSourceID == nil else { throw BotError.storage }

        store.viewInChat(source, from: answer)
        store.loadLater()
        guard store.hasLater, store.messages.count == 101, store.draft == draft else { throw BotError.storage }
        store.send(to: id)
        guard let firstRequest = store.latestRequest, !store.hasLater, store.hasEarlier,
              store.messages.dropLast(2).elementsEqual(tail.lines.suffix(58)),
              store.messages.dropLast().last?.text == draft, store.sourceVisit == nil,
              store.expandedSourceID == nil, store.draft.isEmpty else { throw BotError.storage }
        let followUp = "Follow up with Legal on Friday."
        store.updateDraft(followUp, for: id)
        store.send(to: id)
        store.send(to: id) // A repeated submit without another draft must be a no-op.
        let sent = try BotStore(directory: temp)
        let latest = try db.messages(for: id)
        guard let secondRequest = store.latestRequest, secondRequest != firstRequest,
              store.messages.count == 62, store.messages.dropLast().last?.text == followUp,
              sent.messages == latest, sent.messages == Array(store.messages.suffix(60)),
              sent.messages.last?.id == Int64(n + 5), sent.draft.isEmpty,
              sent.readingPosition(for: id) == nil, !sent.hasLater else { throw BotError.storage }
        print("PASS Swift \(n) messages, bounded reopen at #11, paging, citation round trip, immediate reopen and consecutive sends. Median store init \(durations.sorted()[2]) ms")
        try checkShortChat(store, directory: temp)
    }

    static func checkShortChat(_ store: BotStore, directory: URL) throws {
        try store.create("Briefing")
        let id = store.current.id
        for text in ["Remember that Maya owns Atlas.", "Who owns Atlas?"] {
            store.updateDraft(text, for: id)
            store.send(to: id)
        }
        guard store.messages.count == 4, let answer = store.messages.last, let source = answer.source,
              source.id == store.messages.first?.id else { throw BotError.storage }
        store.toggleSource(for: answer)
        // No scroll when everything fits. A smaller viewport may already have a different first visible row.
        for position in [nil, store.messages[1].id] as [Int64?] {
            store.markReading(position, for: id)
            store.viewInChat(source, from: answer)
            guard let visit = store.sourceVisit, store.readingPosition(for: id) == position else {
                throw BotError.storage
            }
            store.backToAnswer(visit)
            store.flushReadingPosition()
            let reopened = try BotStore(directory: directory)
            guard store.sourceVisit == nil, store.readingPosition(for: id) == position,
                  reopened.current.id == id, reopened.readingPosition(for: id) == position else { throw BotError.storage }
        }
        print("PASS Swift in-page citations preserve the viewport at the end and while reading")
    }

    static func checkNotes() throws {
        // 502 and 4,997 indexed user notes, including two owner changes.
        for every in [20, 2] {
            let temp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: temp) }
            let db = try BotArchive(directory: temp)
            let id = try db.create(named: "Launch review")
            var raw: OpaquePointer?
            guard sqlite3_open(temp.appendingPathComponent(BotArchive.filename).path, &raw) == SQLITE_OK else {
                sqlite3_close(raw)
                throw BotError.storage
            }
            defer { sqlite3_close(raw) }
            let sql = """
            WITH RECURSIVE list(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM list WHERE i<10000)
            INSERT INTO messages (bot,is_user,body,sent,note)
            SELECT '\(id)', i%2, CASE WHEN i=1 THEN 'Remember that Maya owns Atlas.'
            WHEN i=3 OR i=4999 OR i=9999 THEN 'Who owns Atlas?'
            WHEN i=4 THEN 'Maya owns Atlas.'
            WHEN i=4997 THEN 'Actually, Jordan owns Atlas.'
            WHEN i=5000 THEN 'Jordan owns Atlas.'
            WHEN i=9997 THEN 'Actually, Ari owns Atlas.'
            WHEN i=10000 THEN 'Ari owns Atlas.'
            WHEN i%2=0 THEN 'I’ll keep that in the project notes.'
            WHEN i%\(every)=1 THEN 'Remember that Team ' || i || ' is planning a client workshop.'
            ELSE 'Workshop follow-up ' || i || ' for the sales team.' END, 1700000000,
            (i IN (1,4997,9997) OR (i%\(every)=1 AND i NOT IN (3,4999,9999))) FROM list
            """
            guard sqlite3_exec(raw, sql, nil, nil, nil) == SQLITE_OK else { throw BotError.storage }
            func check(_ label: String, _ body: () throws -> Bool) throws {
                var times: [Double] = []
                for _ in 0..<5 {
                    let start = DispatchTime.now().uptimeNanoseconds
                    guard try body() else { throw BotError.storage }
                    times.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6)
                }
                print("PASS Swift \(every == 20 ? 502 : 4997) notes, \(label) median \(times.sorted()[2]) ms")
            }
            try check("reopen tail") {
                let fresh = try BotArchive(directory: temp)
                let answer = try fresh.messagePage(for: id).lines.last
                return answer?.text == "Ari owns Atlas." && answer?.source?.id == 9998
            }
            try check("reread tail") {
                let answer = try db.messagePage(for: id).lines.last
                return answer?.text == "Ari owns Atlas." && answer?.source?.id == 9998
            }
            try check("send owner") {
                let answer = try db.send("Who owns Atlas?", to: id).last
                return answer?.text == "Ari owns Atlas." && answer?.source?.id == 9998
            }
            try check("send topic") {
                let answer = try db.send("What do you remember about Atlas?", to: id).last
                return answer?.text == "Ari owns Atlas." && answer?.source?.id == 9998
            }
            try check("middle") {
                let answer = try db.messagePage(for: id, around: 5001).lines.first { $0.id == 5001 }
                return answer?.text == "Jordan owns Atlas." && answer?.source?.id == 4998
            }
            let old = try db.messagePage(for: id, around: 5).lines.first { $0.id == 5 }
            guard old?.text == "Maya owns Atlas.", old?.source?.id == 2 else { throw BotError.storage }
        }
    }

    static func checkWeb(_ url: URL, count: Int) async throws {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 402, height: 874), configuration: config)
        func open() async throws {
            guard view.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent()) != nil else {
                throw BotError.missing
            }
            for _ in 0..<100 {
                try await Task.sleep(for: .milliseconds(50))
                if !view.isLoading, try await view.evaluateJavaScript("!!document.querySelector('#log')") as? Bool == true { return }
            }
            throw BotError.storage
        }
        try await open()
        let seed = """
        const messages = Array.from({length:n}, (_, i) => ({
          role:i%2 ? 'bot' : 'user', at:1700000000,
          text:i===10 ? 'Remember that Maya owns Atlas.' : i===n-2 ? 'Who owns Atlas?' :
               i===n-1 ? 'Maya owns Atlas.' : 'Review entry ' + i
        }));
        const bots = [{id:'bot-1', name:'Launch review', draft:'Check with Maya', messages},
                      {id:'bot-2', name:'Hiring', draft:'Check with Jordan', messages:[]}];
        localStorage.setItem('proactive:phone:bots:v1', JSON.stringify({version:1, selectedID:'bot-1', bots}));
        localStorage.setItem('proactive:phone:reading:v1:bot-1', JSON.stringify({count:n,index:10,offset:0}));
        """
        _ = try await view.callAsyncJavaScript(seed, arguments: ["n":count], in: nil, contentWorld: .page)
        try await open()
        let check = """
        const $ = selector => document.querySelector(selector), stream = $('#stream'), field = $('textarea');
        const expect = (ok, label) => { if (!ok) throw Error(label) };
        const bubbles = document.getElementsByClassName('message');
        const idx = () => Number([...bubbles].find(b => b.getBoundingClientRect().bottom > stream.getBoundingClientRect().top + 1).dataset.index);
        expect(idx() === 10 && bubbles.length <= 180, 'reopen');
        expect(field.value === 'Check with Maya', 'legacy draft');
        const jump = $('#latest').getBoundingClientRect();
        expect(jump.width >= 44 && jump.height >= 44 && jump.bottom <= stream.getBoundingClientRect().top,
               'jump target overlaps the conversation');
        // An offscreen WKWebView has no foreground window. Simulate the two
        // foreground scroll events without changing visibility in the app.
        Object.defineProperty(document, 'hidden', {value:false, configurable:true});
        try {
          stream.scrollTop = stream.scrollHeight;
          const boundary = idx();
          stream.dispatchEvent(new Event('scroll'));
          expect(idx() === boundary && +bubbles[0].dataset.index > 0, 'later page');
          stream.scrollTop = 0;
          const earlier = idx();
          stream.dispatchEvent(new Event('scroll'));
          expect(idx() === earlier && +bubbles[0].dataset.index === 0, 'earlier page');
        } finally { delete document.hidden; }
        const put = Storage.prototype.setItem;
        let writes = 0;
        Storage.prototype.setItem = function(key, value) {
          if (key === 'proactive:phone:bots:v1') writes++;
          return put.call(this, key, value);
        };
        try {
          for (let i=0; i<100; i++) {
            field.value += 'x';
            field.dispatchEvent(new Event('input', {bubbles:true}));
          }
        } finally { Storage.prototype.setItem = put; }
        expect(writes === 0, 'keystrokes rewrote history');
        $('#latest').click();
        expect(+bubbles[bubbles.length-1].dataset.index === n-1, 'jump');
        $('[data-go="source"]').click();
        $('[data-go="context"]').click();
        expect($('.context-target').dataset.index === '10', 'source');
        $('#back-answer').click();
        expect(document.activeElement.dataset.index === String(n-1), 'return');
        expect(bubbles.length <= 180 && field.value === 'Check with Maya' + 'x'.repeat(100), 'draft or window');
        """
        _ = try await view.callAsyncJavaScript(check, arguments: ["n":count], in: nil, contentWorld: .page)
        try await open()
        guard try await view.evaluateJavaScript("document.querySelector('textarea').value === 'Check with Maya' + 'x'.repeat(100)") as? Bool == true else {
            throw BotError.storage
        }
        let retry = """
        const key = 'proactive:phone:bots:v1';
        const field = document.querySelector('textarea'), send = document.querySelector('#composer button');
        const set = Storage.prototype.setItem;
        try {
          Storage.prototype.setItem = () => { throw new DOMException('Full', 'QuotaExceededError') };
          field.value = 'Follow up with Legal';
          field.dispatchEvent(new Event('input', {bubbles:true}));
          send.click();
          if (field.value !== 'Follow up with Legal' ||
              JSON.parse(localStorage.getItem(key)).bots[0].messages.length !== n ||
              document.querySelector('#log .message:last-of-type').dataset.index !== String(n-1)) {
            throw Error('A failed send cleared the draft or published a turn');
          }
        } finally { Storage.prototype.setItem = set; }
        send.click();
        const messages = JSON.parse(localStorage.getItem(key)).bots[0].messages;
        if (field.value !== '' || messages.length !== n+2 || messages[n].text !== 'Follow up with Legal') {
          throw Error('Retry did not save exactly one turn');
        }
        """
        _ = try await view.callAsyncJavaScript(retry, arguments: ["n":count], in: nil, contentWorld: .page)
        try await open()
        guard try await view.evaluateJavaScript("document.querySelector('textarea').value === ''") as? Bool == true else {
            throw BotError.storage
        }
        let switchBot = """
        const key = 'proactive:phone:bots:v1', before = localStorage.getItem(key);
        const put = Storage.prototype.setItem;
        let writes = 0;
        Storage.prototype.setItem = function(k, v) {
          if (k === key) writes++;
          return put.call(this, k, v);
        };
        try {
          document.querySelector('[data-go="bots"]').click();
          document.querySelector('[data-go="open"][data-id="bot-2"]').click();
        } finally { Storage.prototype.setItem = put; }
        if (writes || localStorage.getItem(key) !== before) throw Error('Switch rewrote history');
        """
        _ = try await view.callAsyncJavaScript(switchBot, arguments: [:], in: nil, contentWorld: .page)
        try await open()
        guard try await view.evaluateJavaScript("document.querySelector('textarea').value === 'Check with Jordan' && !document.querySelector('.message')") as? Bool == true else {
            throw BotError.storage
        }
        print("PASS WebKit \(count) messages, bounded DOM, edits and switch without transcript writes, citations, reload and quota retry")
    }
}
