package com.litedesk.mobile.util

import org.bouncycastle.crypto.generators.Argon2BytesGenerator
import org.bouncycastle.crypto.params.Argon2Parameters
import java.nio.charset.StandardCharsets
import java.security.SecureRandom
import java.util.Base64

/**
 * Generates RFC 9106 Argon2id PHC strings compatible with Rust `argon2 = "0.5"`
 * (`PasswordHash::new` & `Argon2::default().verify_password`) used by `litedesk-server`.
 */
object Argon2idHasher {

    private const val MEMORY_KIB = 19_456
    private const val ITERATIONS = 2
    private const val PARALLELISM = 1
    private const val HASH_LEN = 32
    private const val SALT_LEN = 16

    fun hashPasswordPhc(password: String, saltOverride: ByteArray? = null): String {
        val salt = saltOverride ?: ByteArray(SALT_LEN).also { SecureRandom().nextBytes(it) }
        val params = Argon2Parameters.Builder(Argon2Parameters.ARGON2_id)
            .withVersion(Argon2Parameters.ARGON2_VERSION_13)
            .withIterations(ITERATIONS)
            .withMemoryAsKB(MEMORY_KIB)
            .withParallelism(PARALLELISM)
            .withSalt(salt)
            .build()

        val gen = Argon2BytesGenerator()
        gen.init(params)
        val out = ByteArray(HASH_LEN)
        gen.generateBytes(password.toByteArray(StandardCharsets.UTF_8), out, 0, out.size)

        val encoder = Base64.getEncoder().withoutPadding()
        val saltB64 = encoder.encodeToString(salt)
        val hashB64 = encoder.encodeToString(out)
        return "\$argon2id\$v=19\$m=$MEMORY_KIB,t=$ITERATIONS,p=$PARALLELISM\$$saltB64\$$hashB64"
    }
}
