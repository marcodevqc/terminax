// Reconnecting a serial Pane whose device was unplugged (M7-01).

/** How long Reconnect waits for an unplugged serial device to come back. */
export const SERIAL_WAIT_MS = 60_000;
/** The port is not there (unplugged): serial.rs `open_error` says so in these words. */
export const deviceGone = (e: unknown) => / is not there\. Is the device plugged in\?/.test(typeof e === "object" && e && "reason" in e ? String((e as { reason: unknown }).reason) : String(e));
