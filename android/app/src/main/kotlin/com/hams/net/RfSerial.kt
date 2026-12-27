package com.hams.net

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.bluetooth.BluetoothDevice
import android.content.Context
import android.content.Intent
import android.hardware.usb.UsbManager
import android.os.Build
import com.hams.net.core.StreamSerialPort
import com.hams.net.core.UsbLine
import com.hams.net.core.UsbSerialPort
import com.hams.net.core.OpenTnc
import com.hams.net.core.UsbGrantNeeded
import com.hoho.android.usbserial.driver.UsbSerialProber
import java.util.UUID

object RfSerial {
    private val SPP: UUID = UUID.fromString("00001101-0000-1000-8000-00805F9B34FB")

    /** Broadcast by Android when the member answers the USB permission dialog. */
    const val USB_GRANT = "com.hams.net.USB_GRANT"

    /** The first USB serial device (a TNC or a radio's serial line), or null; throws [UsbGrantNeeded] until the member has allowed it. */
    fun openUsb(context: Context, baud: Int = 9600): OpenTnc? {
        val manager = context.getSystemService(Context.USB_SERVICE) as UsbManager
        val driver = UsbSerialProber.getDefaultProber().findAllDrivers(manager).firstOrNull() ?: return null
        if (!manager.hasPermission(driver.device)) throw UsbGrantNeeded {
            // Mutable because Android adds the answer to the intent; naming the package keeps it inside this app.
            val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val answer = Intent(USB_GRANT).setPackage(context.packageName)
            manager.requestPermission(driver.device, PendingIntent.getBroadcast(context, 0, answer, flags))
        }
        val connection = manager.openDevice(driver.device) ?: return null
        val usb = driver.ports[0]
        usb.open(connection)
        usb.setParameters(baud, 8, 1, 0)
        val line = object : UsbLine {
            override fun write(data: ByteArray, timeoutMs: Int) = usb.write(data, timeoutMs)
            override fun read(buffer: ByteArray, timeoutMs: Int): Int = try { usb.read(buffer, timeoutMs) } catch (e: java.io.IOException) { -1 }
        }
        val port = UsbSerialPort(line)
        return OpenTnc(port, port.input()) { usb.close() }
    }

    /** A paired Bluetooth TNC over SPP (RFCOMM); needs the BLUETOOTH_CONNECT permission, which the caller has asked for. */
    @SuppressLint("MissingPermission")
    fun openBluetooth(device: BluetoothDevice): OpenTnc {
        val socket = device.createRfcommSocketToServiceRecord(SPP)
        socket.connect()
        return OpenTnc(StreamSerialPort(socket.outputStream), socket.inputStream) { socket.close() }
    }
}
