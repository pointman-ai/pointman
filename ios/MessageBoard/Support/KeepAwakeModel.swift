import Foundation

// What the Keep awake page needs from the app: who may change a machine's settings, and the write to core
// (`NodeService.UpdateNodeSettings`, through BoardV1+NodeSettings.swift). MB-782.

extension AppModel {
    /// who approved a machine's key, by handle
    func approver(of machine: String) -> String? { machineApprovers[machine] }

    /// The person who approved the machine's key, and the workspace's owners. Core checks it again.
    func canChangeSettings(of machine: String) -> Bool {
        AwakeAccess.canChange(me: me?.handle, approvedBy: approver(of: machine), role: workspaceRole)
    }

    /// The page's writes and reloads, through core
    var awakeBackend: AwakeBackend {
        AwakeBackend(
            write: { [weak self] machine, settings, mask, version in
                guard let api = self?.api else { throw AwakeWriteError.failed("Not connected.") }
                return try await api.updateNodeSettings(machine: machine, settings: settings, mask: mask, version: version)
            },
            reload: { [weak self] machine in
                await self?.refreshStatus()
                return self?.machines.first { $0.machine == machine }?.settingsNode
            },
            job: { [weak self] id in
                guard let api = self?.api else { return nil }
                return await api.awakeJob(id)
            })
    }
}
