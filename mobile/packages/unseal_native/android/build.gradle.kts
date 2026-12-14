group = "app.unseal.unseal_native"
version = "1.0"

plugins {
    id("com.android.library")
}

android {
    namespace = "app.unseal.unseal_native"
    compileSdk { version = release(36) { minorApiLevel = 1 } }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") { java.srcDirs("src/main/kotlin") }
        getByName("test") { java.srcDirs("src/test/kotlin") }
    }

    defaultConfig {
        minSdk = 36
        consumerProguardFiles("consumer-rules.pro")
    }

    buildFeatures { buildConfig = true }

    testOptions {
        unitTests.all {
            it.useJUnitPlatform()
            // The real Rust core, built for this computer by `cargo build --release` in mobile/rust.
            it.systemProperty("jna.library.path", file("../../../rust/target/release").path)
            it.systemProperty("unseal.vectors", file("../../../../desktop/crates/unseal-proto/testvectors.json").path)
        }
    }
}

kotlin {
    compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
}

dependencies {
    // For the bindings of the Rust core.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.lifecycle:lifecycle-common:2.9.4")
    val camera = "1.5.1"
    implementation("androidx.camera:camera-camera2:$camera")
    implementation("androidx.camera:camera-lifecycle:$camera")
    implementation("androidx.camera:camera-view:$camera")
    // Reads the QR code on the phone itself, without Google services.
    implementation("com.google.zxing:core:3.5.3")

    testImplementation("org.jetbrains.kotlin:kotlin-test-junit5")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
    testImplementation("net.java.dev.jna:jna:5.17.0")
    testImplementation("org.json:json:20250517")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}
