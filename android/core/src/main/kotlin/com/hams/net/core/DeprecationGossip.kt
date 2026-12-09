package com.hams.net.core

import uniffi.hams_net_ffi.DeprecationList
import uniffi.hams_net_ffi.ListChange
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketException
import java.net.SocketTimeoutException

/** UDP 8444, the Hamlink broadcast port, on the Internet and on RF alike (tcp 5710 is retired). */
const val GOSSIP_PORT = 8444
private const val TIMEOUT_MS = 5_000
private const val MAX_REPLY_BYTES = 262_144
private const val MAX_EXCHANGE_MS = 15_000L
private const val MAX_DATAGRAM = 65_507

/**
 * Gossip of the signed deprecation list with a neighbouring router on UDP 8444 (docs/proposals/IPV6_DEPRECATION_LIST.md in hams_com):
 * send the datagram `HAMS-GOSSIP <held seq>`; a neighbour holding a newer list answers the chain of signed documents it got from hams.com,
 * which the Rust core verifies and orders by sequence number exactly like a document from hams.com. Nothing but those signed
 * documents is ever sent; bad or out of line documents are skipped.
 */
object DeprecationGossip {
    /** Ask one neighbour; returns the changes of the documents that verified and lined up (empty on any failure). */
    fun ask(list: DeprecationList, host: String, port: Int = GOSSIP_PORT): List<ListChange> = try {
        DatagramSocket().use { socket ->
            socket.soTimeout = TIMEOUT_MS
            val request = list.gossipRequest().toByteArray()
            socket.send(DatagramPacket(request, request.size, InetSocketAddress(host, port)))
            // the reply is one or more datagrams; it ends when the neighbour is silent for the timeout, 256 KiB are read or 15 seconds have passed
            val reply = java.io.ByteArrayOutputStream()
            val buf = ByteArray(MAX_DATAGRAM)
            // a neighbour sending a datagram just inside the silence timeout must not hold the caller: the exchange has an end
            val end = System.nanoTime() + MAX_EXCHANGE_MS * 1_000_000
            try {
                while (reply.size() < MAX_REPLY_BYTES && System.nanoTime() < end) {
                    val p = DatagramPacket(buf, buf.size)
                    socket.receive(p)
                    reply.write(buf, 0, p.length)
                }
            } catch (e: SocketTimeoutException) {
                // done
            }
            list.acceptGossip(String(reply.toByteArray(), Charsets.UTF_8))
        }
    } catch (e: java.io.IOException) {
        emptyList()
    }
}

/** Answers neighbours on UDP 8444 (or `port`) with the stored signed chain when the held list is newer than theirs. */
class GossipServer(private val list: DeprecationList, port: Int = GOSSIP_PORT, bind: String? = null) {
    private val server = DatagramSocket(null).apply {
        reuseAddress = true
        bind(if (bind == null) InetSocketAddress(port) else InetSocketAddress(InetAddress.getByName(bind), port))
    }
    private val worker = Thread(::serve, "hams-gossip").apply { isDaemon = true }

    val port: Int get() = server.localPort

    fun start() = worker.start()

    fun stop() {
        server.close()
    }

    // One request datagram, one reply datagram; anything that is not a request gets nothing.
    private fun serve() {
        val buf = ByteArray(MAX_REQUEST_BYTES)
        while (!server.isClosed) {
            try {
                val p = DatagramPacket(buf, buf.size)
                server.receive(p)
                val reply = list.gossipReply(String(buf, 0, p.length, Charsets.UTF_8)).toByteArray()
                if (reply.isNotEmpty() && reply.size <= MAX_DATAGRAM) server.send(DatagramPacket(reply, reply.size, p.socketAddress))
            } catch (e: SocketException) {
                return // closed
            } catch (e: java.io.IOException) {
                continue
            }
        }
    }
}

private const val MAX_REQUEST_BYTES = 64
