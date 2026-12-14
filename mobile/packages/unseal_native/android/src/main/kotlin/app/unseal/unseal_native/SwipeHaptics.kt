package app.unseal.unseal_native

import android.content.Context
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.VibrationEffect.Composition.PRIMITIVE_CLICK
import android.os.VibrationEffect.Composition.PRIMITIVE_LOW_TICK
import android.os.VibrationEffect.Composition.PRIMITIVE_THUD
import android.os.VibrationEffect.Composition.PRIMITIVE_TICK
import android.os.VibratorManager

/**
 * Haptics of the swipe: a fine grain that grows with the movement, clicks on top of it at equal distances and a dense hit
 * at the end. Simple motors get only the clicks. Follows the vibration settings of the phone.
 */
internal class SwipeHaptics(context: Context) {
    private val vibrator = context.getSystemService(VibratorManager::class.java).defaultVibrator
    private val rich = vibrator.areAllPrimitivesSupported(PRIMITIVE_LOW_TICK, PRIMITIVE_TICK, PRIMITIVE_CLICK, PRIMITIVE_THUD)
    private val touch = VibrationAttributes.createForUsage(VibrationAttributes.USAGE_TOUCH)
    private var last = 0

    fun begin() {
        last = 0
        if (rich) play(PRIMITIVE_TICK to 0.5f) else play(VibrationEffect.EFFECT_TICK)
    }

    fun update(progress: Double) {
        val p = progress.coerceIn(0.0, 1.0).toFloat()
        val grain = (p * GRAINS).toInt()
        if (grain == last) return
        val step = grain / GRAINS_PER_CLICK != last / GRAINS_PER_CLICK
        last = grain
        when {
            rich && step -> play(PRIMITIVE_TICK to 0.3f + 0.5f * p)
            rich -> play(PRIMITIVE_LOW_TICK to 0.12f + 0.48f * p * p)
            step -> play(VibrationEffect.EFFECT_TICK)
        }
    }

    fun cancel() = if (rich) play(PRIMITIVE_LOW_TICK to 0.35f) else Unit

    fun finish() = if (rich) play(PRIMITIVE_CLICK to 1f, PRIMITIVE_THUD to 0.7f) else play(VibrationEffect.EFFECT_HEAVY_CLICK)

    private fun play(vararg hits: Pair<Int, Float>) {
        val effect = VibrationEffect.startComposition()
        for ((primitive, scale) in hits) effect.addPrimitive(primitive, scale)
        vibrator.vibrate(effect.compose(), touch)
    }

    private fun play(effect: Int) = vibrator.vibrate(VibrationEffect.createPredefined(effect), touch)

    private companion object {
        const val GRAINS_PER_CLICK = 4
        const val GRAINS = 14 * GRAINS_PER_CLICK
    }
}
