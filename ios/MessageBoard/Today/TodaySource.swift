import Foundation

// What Edit Today and the todos' history read from core (docs/dev/today.md): the API, or a fake in tests and
// renders. Shared with the Mac.

protocol TodaySource {
    func today(sections: [String]?, available: Bool) async throws -> TodayPage
    func todos(day: String?) async throws -> TodoDay
    func todoDays(before: String?, limit: Int) async throws -> [TodoDayCount]
}

extension API: TodaySource {}
