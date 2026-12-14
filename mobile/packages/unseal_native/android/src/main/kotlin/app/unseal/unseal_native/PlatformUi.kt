package app.unseal.unseal_native

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.HapticFeedbackConstants
import java.io.ByteArrayOutputStream
import kotlin.math.roundToInt

/** Symbols and haptics. */
internal class PlatformUi(private val context: Context, private val activity: () -> Activity?) : PlatformUiApi {
    private val swipe = SwipeHaptics(context)

    /** The interface names symbols as iOS does; here they are drawings of our own (`res/drawable`). The weight is not used. */
    override fun symbol(name: String, size: Double, weight: SymbolWeight): SymbolImage? {
        val id = SYMBOLS[name] ?: return null
        val drawable = context.getDrawable(id) ?: return null
        val side = size * BOX
        val px = (side * SCALE).roundToInt()
        val bitmap = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888)
        drawable.setBounds(0, 0, px, px)
        drawable.draw(Canvas(bitmap))
        val png = ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        return SymbolImage(png, side, side, SCALE)
    }

    override fun feedback(kind: Haptic) {
        val effect = when (kind) {
            Haptic.SUCCESS -> HapticFeedbackConstants.CONFIRM
            Haptic.ERROR -> HapticFeedbackConstants.REJECT
            Haptic.LIGHT -> HapticFeedbackConstants.CONTEXT_CLICK
        }
        activity()?.window?.decorView?.performHapticFeedback(effect)
    }

    override fun swipePrepare() = Unit
    override fun swipeBegin() = swipe.begin()
    override fun swipeUpdate(progress: Double) = swipe.update(progress)
    override fun swipeCancel() = swipe.cancel()
    override fun swipeFinish() = swipe.finish()
    override fun swipeStop() = Unit

    private companion object {
        const val SCALE = 3.5

        /** A drawing fills about 20 of its 24 units, a symbol of iOS is about as high as its point size. */
        const val BOX = 1.3
        val SYMBOLS = mapOf(
            "gearshape" to R.drawable.unseal_settings,
            "laptopcomputer" to R.drawable.unseal_laptop,
            "lock.fill" to R.drawable.unseal_lock,
            "lock.slash" to R.drawable.unseal_lock_slash,
            "qrcode.viewfinder" to R.drawable.unseal_qr,
            "shield.lefthalf.filled" to R.drawable.unseal_shield,
            "chevron.right" to R.drawable.unseal_chevron_right,
            "chevron.left" to R.drawable.unseal_chevron_left,
            "fingerprint" to R.drawable.unseal_fingerprint,
            "plus" to R.drawable.unseal_plus,
            "checkmark" to R.drawable.unseal_check,
            "arrow.right.circle" to R.drawable.unseal_swipe,
            "hand.tap" to R.drawable.unseal_tap,
            "exclamationmark.triangle" to R.drawable.unseal_warning,
            "exclamationmark.triangle.fill" to R.drawable.unseal_warning_fill,
            "arrow.triangle.2.circlepath" to R.drawable.unseal_sync,
        )
    }
}
