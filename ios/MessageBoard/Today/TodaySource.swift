import Foundation

// What the todos' history reads from core (docs/dev/today.md): the API, or a fake in tests and renders. Shared
// with the Mac.

protocol TodaySource {
    func todos(day: String?) async throws -> TodoDay
    func todoDays(before: String?, limit: Int) async throws -> [TodoDayCount]
}

extension API: TodaySource {}
