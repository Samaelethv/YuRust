package fr.ytmusicnative.app.player

/**
 * Adresses des titres dans le lecteur : `ytm://video/<videoId>`. Elles ne sont jamais
 * téléchargées telles quelles : [YtmDataSource] les résout au moment de la lecture (fichier
 * local via [LocalMediaResolver], sinon flux YouTube via `YtmCore.streamInfo`).
 */
object MediaUris {
    const val SCHEME = "ytm"
    private const val PREFIX = "$SCHEME://video/"

    fun forVideo(videoId: String): String = PREFIX + videoId

    /** `videoId` d'une adresse `ytm://video/…`, sinon `null`. */
    fun videoId(uri: String?): String? =
        uri?.takeIf { it.startsWith(PREFIX) }?.substring(PREFIX.length)?.substringBefore('?')
            ?.takeIf { it.isNotEmpty() }
}

/** Découpage des requêtes audio en plages (YouTube bride les requêtes sans plage). */
object ChunkPlan {
    /** Taille d'une requête `Range` (comme le bureau : 512 Kio, ≪ 10 Mo). */
    const val BLOCK_SIZE: Long = 512L * 1024

    /** Longueur de la prochaine plage à partir de `position`, bornée à la fin du flux. */
    fun nextLength(position: Long, endExclusive: Long, block: Long = BLOCK_SIZE): Long =
        (endExclusive - position).coerceAtLeast(0).coerceAtMost(block)

    /** URL demandant la plage `[start, end]` par paramètre quand le serveur ignore `Range`. */
    fun withQueryRange(url: String, start: Long, end: Long): String {
        val sep = if ('?' in url) '&' else '?'
        return "$url${sep}range=$start-$end"
    }
}
