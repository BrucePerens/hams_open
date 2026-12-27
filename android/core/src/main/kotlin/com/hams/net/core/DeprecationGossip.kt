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
            // connected: the socket takes datagrams only from the neighbour it addressed
            socket.connect(InetSocketAddress(host, port))
            val request = list.gossipRequest().toByteArray()
            socket.send(DatagramPacket(request, request.size))
            // the reply is one or more datagrams; it ends when the neighbour is silent for the timeout, 256 KiB are read or 15 seconds have passed
            val reply = java.io.ByteArrayOutputStream()
            val buf = ByteArray(MAX_DATAGRAM)
            // a neighbour sending a datagram just inside the silence timeout must not hold the caller: the exchange has an end
            val end = System.nanoTime() + MAX_EXCHANGE_MS * 1_000_000
            try {
                while (reply.size() < MAX_REPLY_BYTES && System.nanoTime() < end) {
                    val p = DatagramPacket(buf, buf.size)
                    socket.receive(p)
                    // a neighbour that wants proof of the source answers a short `HAMS-COOKIE <hex>`: ask again with it
                    val cookie = GossipCookie.parseCookieReply(String(buf, 0, p.length, Charsets.UTF_8))
                    if (cookie != null && reply.size() == 0) {
                        val again = GossipCookie.withCookie(list.gossipRequest(), cookie).toByteArray()
                        socket.send(DatagramPacket(again, again.size))
                        continue
                    }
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

    private val cookies = GossipCookie()

    // The chain goes only to a source that proved it can receive: a request without the cookie for its address gets a short
    // `HAMS-COOKIE` (about the size of the request), so a spoofed request cannot make this node send a large datagram to a victim.
    private fun answer(request: String, source: ByteArray): String {
        val words = request.trim().split(' ').filter { it.isNotEmpty() }
        if (words.size < 2 || words[0] != "HAMS-GOSSIP" || words[1].toULongOrNull() == null) return ""
        if (words.size == 2) return "HAMS-COOKIE ${cookies.forSource(source)}\n"
        if (words.size != 3 || !cookies.valid(source, words[2])) return ""
        return list.gossipReply("HAMS-GOSSIP ${words[1]}")
    }

    // One request datagram, one reply datagram; anything that is not a request gets nothing.
    private fun serve() {
        val buf = ByteArray(MAX_REQUEST_BYTES)
        while (!server.isClosed) {
            try {
                val p = DatagramPacket(buf, buf.size)
                server.receive(p)
                val reply = answer(String(buf, 0, p.length, Charsets.UTF_8), p.address.address).toByteArray()
                if (reply.isNotEmpty() && reply.size <= MAX_DATAGRAM) server.send(DatagramPacket(reply, reply.size, p.socketAddress))
            } catch (e: SocketException) {
                return // closed
            } catch (e: java.io.IOException) {
                continue
            } catch (e: RuntimeException) {
                continue // a failure in the core on one datagram must not end the server
            }
        }
    }
}

private const val MAX_REQUEST_BYTES = 64

/** The stateless proof of source for the gossip server: a keyed hash of the requester's address under a secret picked at start. */
class GossipCookie {
    private val key = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) }

    fun forSource(source: ByteArray): String {
        val mac = javax.crypto.Mac.getInstance("HmacSHA256").apply { init(javax.crypto.spec.SecretKeySpec(key, "HmacSHA256")) }
        return mac.doFinal(source).take(6).joinToString("") { "%02x".format(it) }
    }

    fun valid(source: ByteArray, cookie: String) = java.security.MessageDigest.isEqual(forSource(source).toByteArray(), cookie.toByteArray())

    companion object {
        /** The cookie in a `HAMS-COOKIE <hex>` datagram, or null when the text is anything else. */
        fun parseCookieReply(text: String): String? {
            val words = text.trim().split(' ')
            return if (words.size == 2 && words[0] == "HAMS-COOKIE" && words[1].matches(Regex("[0-9a-f]{12}"))) words[1] else null
        }

        /** A request line with the cookie appended. */
        fun withCookie(request: String, cookie: String) = "${request.trim()} $cookie\n"
    }
}
