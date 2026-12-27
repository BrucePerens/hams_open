package com.hams.net

import android.content.Intent
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.ProxyInfo
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import com.hams.net.core.ProcessTx
import com.hams.net.core.DeprecationRuntime
import com.hams.net.core.DirectoryClient
import com.hams.net.core.HamRouting
import com.hams.net.core.HamResolver
import com.hams.net.core.Ipv6Prefix
import com.hams.net.core.JvmCrypto
import com.hams.net.core.LinkGuard
import com.hams.net.core.LinkType
import com.hams.net.core.LocalProxy
import com.hams.net.core.PacketSink
import com.hams.net.core.PeerTable
import com.hams.net.core.TunLoop
import com.hams.net.core.TunnelEngine
import com.hams.net.core.UdpDatagrams
import java.io.FileInputStream
import java.io.FileOutputStream

/**
 * The on-demand tunnel. Only the ham-network prefix is routed into the interface (HamRouting.vpnRoutes), so all other traffic never
 * enters it; `.ham` names and whitelisted sites reach the app's local proxy through a PAC (Android 10 and later). The first packet
 * (or the first proxy request) toward a member /60 makes the WireGuard peer ([PeerTable] over [TunnelEngine], userspace WireGuard in the
 * shared Rust core). Refuses to start without an enrolment or when any connected non-VPN network is not a plain internet link,
 * and shuts down if such a network appears while it is up.
 */
class HamsVpnService : VpnService() {
    private var tun: ParcelFileDescriptor? = null
    private var deprecation: DeprecationRuntime? = null
    private var proxy: LocalProxy? = null
    private var udp: UdpDatagrams? = null
    private var loop: TunLoop? = null
    private var linkCallback: ConnectivityManager.NetworkCallback? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val enrolment = EnrolmentStore.load(this)
        if (enrolment == null || tun != null || !LinkGuard.mayStart(currentLinks())) {
            if (tun == null) stopSelf()
            return if (tun == null) START_NOT_STICKY else START_STICKY
        }
        val network = Ipv6Prefix.parse(enrolment.hamPrefix) ?: return START_NOT_STICKY.also { stopSelf() }
        val own = Ipv6Prefix.parse(enrolment.prefix60) ?: return START_NOT_STICKY.also { stopSelf() }
        val routing = HamRouting(network, WHITELIST)

        val datagrams = UdpDatagrams { socket -> protect(socket) }
        udp = datagrams
        val toTun = object : PacketSink {
            override fun write(packet: ByteArray) { loop?.sink?.write(packet) }
        }
        val engine = TunnelEngine(KeyVault.privateKey(this), datagrams, toTun)
        val blocklist = ProcessTx.blocklist
        val directory = DirectoryClient(enrolment.token, Portal::post)
        val table = PeerTable({ directory.lookup(it) }, engine, LinkType.INTERNET, { System.currentTimeMillis() / 1000 }, blocklist = blocklist)
        engine.table = table
        val localProxy = LocalProxy(routing, HamResolver(directory, table)).also { it.start() }
        proxy = localProxy
        proxyPort = localProxy.port

        val builder = Builder().setSession("Hamlink").addAddress(own.host(2), 128)
        for (route in routing.vpnRoutes()) {
            val (address, length) = route.split("/")
            builder.addRoute(address, length.toInt())
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            builder.setHttpProxy(ProxyInfo.buildPacProxy(Uri.parse("http://127.0.0.1:${localProxy.port}/proxy.pac")))
        }
        val fd = builder.establish() ?: return START_NOT_STICKY.also { stopSelf() }
        tun = fd
        val tunLoop = TunLoop(FileInputStream(fd.fileDescriptor), FileOutputStream(fd.fileDescriptor), engine)
        loop = tunLoop
        Thread(tunLoop::run, "hams-tun").start()
        Thread({ datagrams.receiveLoop(engine) }, "hams-udp").start()
        deprecation = DeprecationRuntime(enrolment, JvmCrypto, Portal::post, table, blocklist, own.host(2)).also { it.start() }
        watchLinks()
        return START_STICKY
    }

    /** Every connected network except VPNs, so never our own tunnel, which would hide the link underneath it. */
    @Suppress("DEPRECATION")
    private fun currentLinks(): List<LinkType> {
        val manager = getSystemService(ConnectivityManager::class.java)
        return manager.allNetworks.mapNotNull { network ->
            val caps = manager.getNetworkCapabilities(network) ?: return@mapNotNull null
            if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) ||
                !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            ) return@mapNotNull null
            linkType(caps, manager.getLinkProperties(network))
        }
    }

    /** Android calls onLinkPropertiesChanged for each network that connects and again when its DHCP domain changes. */
    private fun watchLinks() {
        val manager = getSystemService(ConnectivityManager::class.java)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
                val caps = manager.getNetworkCapabilities(network) ?: return
                if (linkType(caps, properties) == LinkType.RF) {
                    Handler(Looper.getMainLooper()).post {
                        shutDown()
                        stopSelf()
                    }
                }
            }
        }
        // A NetworkRequest excludes VPN networks unless told otherwise.
        val request = NetworkRequest.Builder().addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).build()
        manager.registerNetworkCallback(request, callback)
        linkCallback = callback
    }

    private fun linkType(caps: NetworkCapabilities, properties: LinkProperties?): LinkType {
        val transports = mutableSetOf<String>()
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) transports += "wifi"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) transports += "cellular"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) transports += "ethernet"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_BLUETOOTH)) transports += "bluetooth"
        return LinkGuard.classify(transports, properties?.domains)
    }

    override fun onDestroy() {
        shutDown()
        super.onDestroy()
    }

    /** Closes the tunnel. The system keeps a VPN service bound while the interface is open, so stopSelf alone is not enough. */
    private fun shutDown() {
        linkCallback?.let { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it) }
        linkCallback = null
        deprecation?.stop()
        loop?.stop()
        proxy?.stop()
        proxyPort = 0
        udp?.close()
        tun?.close()
        tun = null
    }

    companion object {
        val WHITELIST = setOf("hams.com")

        /** The local proxy port while the tunnel is up (read by the emulator test). */
        @Volatile var proxyPort = 0
    }
}
