import Carbon.HIToolbox

/// Escape in each app, for the tray panel, which never has the keyboard. This service of macOS needs no permission. The other app does not get the key, so stop it when the panel closes.
final class EscapeKey {
    private var key: EventHotKeyRef?, handler: EventHandlerRef?
    private let action: () -> Void

    init(_ action: @escaping () -> Void) {
        self.action = action
        var event = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, _, own in
            Unmanaged<EscapeKey>.fromOpaque(own!).takeUnretainedValue().action()
            return noErr
        }, 1, &event, Unmanaged.passUnretained(self).toOpaque(), &handler)
        RegisterEventHotKey(UInt32(kVK_Escape), 0, EventHotKeyID(signature: 0x4F53_5459, id: 1), GetApplicationEventTarget(), 0, &key)
    }

    func stop() {
        if let key { UnregisterEventHotKey(key) }
        if let handler { RemoveEventHandler(handler) }
        (key, handler) = (nil, nil)
    }

    deinit { stop() }
}
