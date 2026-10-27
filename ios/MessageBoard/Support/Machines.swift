import SwiftUI

/// Settings → Machines (iPhone and Mac): computers that sent a key so their agents can hold
/// secrets. Nothing is sealed to one until you approve it, having checked that the fingerprint
/// here is the one it shows (its agent's log, or `pointman machine fingerprint` on it).
struct MachinesSection: View {
    @Environment(AppModel.self) private var model
    @State private var machines: [MachineKey] = []
    @State private var asking: MachineKey?
    @State private var problem: String?

    var body: some View {
        Section {
            if machines.isEmpty {
                Text("None yet").foregroundStyle(.secondary)
                    .settingStop(SettingsItem.machineKeys.id)
            }
            ForEach(machines) { m in row(m) }      // one row each: inline, it was too much for the type checker
            if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } header: {
            Text("Machine keys")
        } footer: {
            Text("Machines whose agents can hold secrets. Approve one only if its fingerprint matches what it shows: its agent's log, or `pointman machine fingerprint` on it.")
        }
        .task { await load() }
        .confirmationDialog("Approve \(asking?.machine ?? "")?", isPresented: Binding(get: { asking != nil },
                                                                                  set: { if !$0 { asking = nil } }),
                            titleVisibility: .visible, presenting: asking) { m in
            Button("It shows \(m.fingerprint): Approve") { Task { await approve(m) } }
            Button("Cancel", role: .cancel) {}
        } message: { m in
            Text("Only if \(MachineNames.shared.name(m.machine)) shows \(m.fingerprint). Then secrets for its agents are sealed to its key.")
        }
    }

    /// A machine's key: its chip, its state, its fingerprint, and Approve or Turn Down while it waits.
    @ViewBuilder private func row(_ m: MachineKey) -> some View {
        // typed apart: as ternaries inside the call, they and the chip took the type checker too long
        let waiting = m.status != "approved"
        let approve: (() -> Void)? = waiting ? { asking = m } : nil
        let turnDown: (() -> Void)? = waiting ? { Task { await reject(m) } } : nil
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                // the machine, with its state, opening it among your machines (MB-660)
                RefChip(model.look(machine: m.machine), url: Ref.machine(m.machine))
                    .settingRef(stop(m), Ref.machine(m.machine))
                Spacer()
                switch m.status {
                case "approved": Label("Approved", systemImage: "checkmark.seal.fill").foregroundStyle(Tone.done)
                case "changed": Label("New key", systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.warm)
                default: Label("Waiting", systemImage: "hourglass").foregroundStyle(Tone.warm)
                }
            }
            .font(.callout)
            Text(m.fingerprint).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            if m.status == "changed", let old = m.approvedFingerprint {
                Text("Still using the approved key \(old) until you approve the new one.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if m.status != "approved" {
                HStack {
                    Button("Approve…") { asking = m }.inkButton()
                    Button("Turn Down", role: .destructive) { Task { await reject(m) } }.buttonStyle(.bordered)
                }
                .font(.callout)
            }
        }
        .padding(.vertical, 2)
        .settingStop(stop(m), activate: approve, delete: turnDown)
        .accessibilityIdentifier("machine-\(m.machine)")
    }

    /// a machine's row's stop on the Mac's page (its chip's is after it)
    private func stop(_ m: MachineKey) -> String {
        m.id == machines.first?.id ? SettingsItem.machineKeys.id : "security.machine.\(MachineNames.shared.name(m.machine))"
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            machines = try await api.machineKeys()
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func approve(_ m: MachineKey) async {
        guard let api = model.api else { return }
        do {
            let approved = try await api.approveMachine(m.machine, fingerprint: m.fingerprint)
            // the key this device seals terminals to (MB-274): its fingerprint worked out here from the key
            // core holds, never core's text, and only if it's the one the person compared (shipwright, [4204])
            if let key = approved.key, let fp = MachineTrust.fingerprint(ofKey: key) {
                if MachineTrust.same(fp, m.fingerprint) {
                    MachineTrust.trust(fp, for: m.machine)
                } else {
                    problem = "Approved, but the key the board holds for \(MachineNames.shared.name(m.machine)) is \(fp), not \(m.fingerprint): this device won't seal terminals to it."
                }
            }
        } catch {
            problem = LoadFailure(error).message
        }
        await load()
    }

    private func reject(_ m: MachineKey) async {
        guard let api = model.api else { return }
        do {
            try await api.rejectMachine(m.machine)
        } catch {
            problem = LoadFailure(error).message
        }
        await load()
    }
}
