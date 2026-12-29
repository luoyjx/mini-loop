import ProactiveDomain
import Testing

@Test func botGreetsAndIntroducesItselfUsingItsOwnName() {
    for text in ["Hi!", "Hello Rowan", "What’s your name?", "Who are you?", "你是谁？"] {
        #expect(BotReply.context(for: text) == .none)
        let reply = BotReply.answer(to: text, botName: "Rowan", previous: ["Unrelated detail"])
        #expect(reply.contains("Rowan"))
        #expect(!reply.contains("Unrelated detail"))
    }
}

@Test func botRecallsOnlyExplicitNotesFromItsSuppliedHistory() {
    let history = ["I remember that this is private", "  REMEMBER that my desk is B12.  ",
                   "Remember that   ", "Do you remember that story?", "记住：我喜欢乌龙茶"]
    #expect(history.map(BotReply.isNote) == [false, true, false, false, true])
    #expect(BotReply.context(for: history[1]) == .none)
    #expect(BotReply.answer(to: history[1], botName: "A", previous: []).contains("B12"))
    let query = " What do you remember?\n"
    #expect(BotReply.context(for: query) == .notes)
    let notes = BotReply.answer(to: query, botName: "A", previous: history)
    #expect(notes == "• my desk is B12.\n• 我喜欢乌龙茶")
    let other = BotReply.answer(to: query, botName: "B", previous: ["Remember that my desk is D4"])
    #expect(other == "• my desk is D4")
    let empty = BotReply.answer(to: query, botName: "A", previous: [])
    #expect(empty.contains("haven’t asked"))
}

@Test func botUsesChronologicalUserMessagesForRecall() {
    let prior = ["First thought", "Another idea", "Most recent thought"]
    let first = "What was my first message?"
    let last = "What did I say?"
    #expect(BotReply.context(for: first) == .first)
    #expect(BotReply.context(for: last) == .last)
    #expect(BotReply.answer(to: first, botName: "A", previous: prior).contains(prior[0]))
    #expect(BotReply.answer(to: last, botName: "A", previous: prior).contains(prior[2]))
    for query in [first, last] {
        #expect(BotReply.answer(to: query, botName: "A", previous: []).contains("first message"))
    }
}

@Test func botFollowsTheCurrentTopicAndDoesNotCarryItIntoANewOne() {
    let topic = "Choosing a new desk"
    let question = "What do you think?"
    #expect(BotReply.context(for: question) == .last)
    let followUp = BotReply.answer(to: question, botName: "A", previous: ["Old topic", topic])
    #expect(followUp.contains(topic))
    #expect(!followUp.contains("Old topic"))
    let current = "Weekend bike routes"
    #expect(BotReply.context(for: current) == .none)
    let next = BotReply.answer(to: current, botName: "A", previous: [topic])
    #expect(next.contains(current))
    #expect(!next.contains(topic))
}
