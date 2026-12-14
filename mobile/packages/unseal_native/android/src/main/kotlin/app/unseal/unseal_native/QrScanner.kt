package app.unseal.unseal_native

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.provider.Settings
import android.util.Size
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.UseCase
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.lifecycle.LifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import io.flutter.plugin.common.StandardMessageCodec
import io.flutter.plugin.platform.PlatformView
import io.flutter.plugin.platform.PlatformViewFactory
import java.util.concurrent.Executors

/** Asks for the camera. The answer is true if it may be used. */
internal fun interface CameraPermission {
    fun request(answer: (Boolean) -> Unit)
}

/**
 * The camera with a QR scanner. The code holds a secret, so it goes straight to the pairing and never to Dart.
 * It is read on the phone by ZXing: no Google services, nothing leaves the app.
 */
internal class QrScannerFactory(
    private val owner: () -> LifecycleOwner?,
    private val permission: CameraPermission,
    private val onCode: (String) -> Unit,
) : PlatformViewFactory(StandardMessageCodec.INSTANCE) {
    override fun create(context: Context, id: Int, args: Any?): PlatformView = QrScannerView(context, owner(), permission, onCode)
}

private class QrScannerView(
    private val context: Context,
    private val owner: LifecycleOwner?,
    permission: CameraPermission,
    private val onCode: (String) -> Unit,
) : PlatformView {
    private val container = FrameLayout(context).apply { setBackgroundColor(Color.BLACK) }
    private val worker = Executors.newSingleThreadExecutor()
    private var camera: ProcessCameraProvider? = null
    private val useCases = mutableListOf<UseCase>()
    private var done = false

    init {
        if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            open()
        } else {
            permission.request { granted -> if (!done) if (granted) open() else explain() }
        }
    }

    override fun getView(): View = container

    override fun dispose() {
        done = true
        camera?.unbind(*useCases.toTypedArray())
        worker.shutdown()
    }

    private fun message(text: String) {
        container.removeAllViews()
        container.addView(
            TextView(context).apply {
                this.text = text
                setTextColor(Color.WHITE)
                textSize = 15f
                gravity = Gravity.CENTER
                setPadding(48, 48, 48, 48)
            },
            FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT),
        )
    }

    private fun explain() {
        message("Нет доступа к камере.\nНажмите, чтобы разрешить его в настройках.")
        container.setOnClickListener {
            val settings = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
            context.startActivity(settings.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }
    }

    private fun open() {
        val owner = owner ?: return message(UNAVAILABLE)
        val preview = PreviewView(context).apply { implementationMode = PreviewView.ImplementationMode.COMPATIBLE }
        container.addView(preview)
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener({
            if (done) return@addListener
            try {
                val provider = future.get()
                val picture = Preview.Builder().build().apply { surfaceProvider = preview.surfaceProvider }
                // The code of the Mac is dense: the usual 640×480 would need the phone right in front of it.
                val sharp = ResolutionSelector.Builder().setResolutionStrategy(
                    ResolutionStrategy(Size(1280, 960), ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER),
                )
                val frames = ImageAnalysis.Builder().setResolutionSelector(sharp.build()).build().apply { setAnalyzer(worker, QrReader(::found)) }
                useCases += listOf(picture, frames)
                camera = provider
                provider.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, picture, frames)
            } catch (_: Exception) {
                message(UNAVAILABLE)
            }
        }, context.mainExecutor)
    }

    private fun found(text: String) {
        container.post {
            if (done) return@post
            done = true
            camera?.unbind(*useCases.toTypedArray())
            onCode(text)
        }
    }

    private companion object {
        const val UNAVAILABLE = "Камера недоступна"
    }
}

/** Finds a code of Unseal in the frames of the camera; other codes are ignored. */
internal class QrReader(private val found: (String) -> Unit) : ImageAnalysis.Analyzer {
    private val reader = MultiFormatReader().apply {
        setHints(mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true))
    }

    override fun analyze(image: ImageProxy) {
        val text = image.use {
            val plane = it.planes[0]
            val luminance = ByteArray(plane.buffer.remaining()).also(plane.buffer::get)
            // The last row may come without its padding.
            read(luminance.copyOf(plane.rowStride * it.height), plane.rowStride, it.width, it.height)
        }
        if (text != null && text.startsWith("unseal://")) found(text)
    }

    fun read(luminance: ByteArray, stride: Int, width: Int, height: Int): String? = try {
        reader.decodeWithState(BinaryBitmap(HybridBinarizer(PlanarYUVLuminanceSource(luminance, stride, height, 0, 0, width, height, false)))).text
    } catch (_: ReaderException) {
        null
    } finally {
        reader.reset()
    }
}
