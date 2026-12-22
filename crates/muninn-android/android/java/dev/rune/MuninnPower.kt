package dev.rune

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build

/**
 * Reports charging state and battery percent to the Rust OCR scheduler.
 *
 * Background recognition on Android waits until the phone is charging and the
 * battery is at least 20%, unless the person presses Recognize now. The sticky
 * battery broadcast needs no extra permission.
 */
object MuninnPower {
    private var watching = false

    /** Start watching battery changes and report the current state. */
    fun install(context: Context) {
        if (!watching) {
            val app = context.applicationContext
            val filter = IntentFilter().apply {
                addAction(Intent.ACTION_BATTERY_CHANGED)
                addAction(Intent.ACTION_POWER_CONNECTED)
                addAction(Intent.ACTION_POWER_DISCONNECTED)
            }
            val receiver = object : android.content.BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) {
                    report(context)
                }
            }
            val registered = runCatching {
                if (Build.VERSION.SDK_INT >= 33) {
                    app.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
                } else {
                    app.registerReceiver(receiver, filter)
                }
            }
            if (registered.isSuccess) {
                watching = true
            }
        }
        report(context)
    }

    /** Read the current battery sticky intent and hand it to Rust. */
    fun report(context: Context) {
        val intent = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val status = intent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL
        val level = intent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = intent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val percent = if (level >= 0 && scale > 0) (level * 100) / scale else 0
        runCatching { nativeReport(charging, percent) }
    }

    /** `dev.rune.MuninnPower.nativeReport(boolean, int): void` */
    @JvmStatic
    private external fun nativeReport(charging: Boolean, percent: Int)
}
