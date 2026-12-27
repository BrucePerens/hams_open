package com.hams.net.core

/**
 * Classifies the underlying link from its transport names and DNS search domains; anything not clearly an internet link is RF and refused.
 * A Wi-Fi or Ethernet link to an AREDN mesh node looks like any other, except that the node hands out the `local.mesh` domain. A mesh
 * that does not announce that domain cannot be told apart.
 */
object LinkGuard {
    private val internet = setOf("wifi", "cellular", "ethernet")
    private val modifiers = setOf("validated", "vpn")

    fun classify(transports: Set<String>, domains: String? = null): LinkType {
        val real = transports - modifiers
        return if (real.isNotEmpty() && real.all { it in internet } && !isMesh(domains)) LinkType.INTERNET else LinkType.RF
    }

    /** [domains] is Android's `LinkProperties.domains`: the search domains separated by commas or spaces. */
    private fun isMesh(domains: String?) = domains.orEmpty().lowercase().split(',', ' ')
        .map { it.trimEnd('.') }.any { it == "local.mesh" || it.endsWith(".local.mesh") }

    /** May the tunnel start over these networks: there is at least one and none of them is RF. */
    fun mayStart(links: List<LinkType>) = links.isNotEmpty() && links.all { it == LinkType.INTERNET }
}

/** The private key lives only here (on a device it comes from the Keystore); it is never in toString or anything sent. */
class KeyHolder(private val privateKey: String, val publicKey: String) {
    fun privateKeyForTunnel(): String = privateKey
    override fun toString() = "KeyHolder(publicKey=$publicKey)"
}

object CaGuidance {
    fun text(): String = """
        Hamlink uses its own certificate authority for .ham sites. To use them in a browser, install the Hamlink CA as a user certificate: Settings, Security, Encryption and credentials, Install a certificate, CA certificate.

        Chrome and Firefox on Android trust user-installed CAs, so .ham sites open there without warnings.
        Most other apps (banking, messaging, many in-app browsers) will not trust a user CA; they cannot open .ham sites over HTTPS. That is expected: only .ham, ham-network and whitelisted traffic is sent through the proxy, and everything else on your phone is untouched.
    """.trimIndent()
}
