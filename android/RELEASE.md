# Android release builds (Hamlink app)

Store text, privacy answers and permission justifications are in hams_com `docs/runbooks/PHONE_STORES.md`. The relay release hold applies: nothing here is published until Bruce lifts it.

## Google Play (signed bundle)

The upload key is made and kept by its owner (Bruce); it is never in this repository or in a build log. Create it once, offline:

    keytool -genkeypair -v -keystore hamlink-upload.jks -alias hamlink -keyalg RSA -keysize 4096 -validity 9125

Build the bundle (JDK 21, Gradle 8.10, Android SDK platform 35, NDK 28.2.13676358, `rustup target add aarch64-linux-android x86_64-linux-android`):

    HAMS_ANDROID_KEYSTORE=/path/hamlink-upload.jks HAMS_ANDROID_KEYSTORE_PASSWORD=... HAMS_ANDROID_KEY_ALIAS=hamlink HAMS_ANDROID_KEY_PASSWORD=... \
      gradle :core:test :app:bundleRelease

The bundle is `app/build/outputs/bundle/release/app-release.aab`. Enrol in Play App Signing when the console asks; Google then holds the app signing key and this key is only the upload key. Raise `versionCode` in `app/build.gradle.kts` for every upload.

## Sideload and F-Droid (unsigned)

    gradle :app:assembleRelease     # no HAMS_ANDROID_* variables: app/build/outputs/apk/release/app-release-unsigned.apk

Sign it with `apksigner` for a sideload, or hand it to F-Droid as is: `fdroid/com.hams.net.yml` is the build recipe (the submission to fdroiddata is a step for Bruce). The APK carries no dependency-metadata blob and no stamps, so two builds of one commit with the same toolchain give the same bytes.

## Check before a release

    python3 tools/check_release_config.py --release  # (--release also refuses an empty pinned key list) signing only from the environment, no key files, no unjustified permission
