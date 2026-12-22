package com.hams.net.core

/**
 * The one [Blocklist] and [TxHolds] of this process. The RF keying gate and the deprecation channel (a signed `disabled` status, listed
 * keys) must share them, or a signed disable would land on a list the gate never reads.
 */
object ProcessTx {
    val holds = TxHolds()
    val blocklist = Blocklist()

    /** The keying gate for the RF interface, built on the shared holds and blocklist. */
    fun gate(): TxGate = OwnedTxGate(DemoLock(false, holds), holds, blocklist)
}
