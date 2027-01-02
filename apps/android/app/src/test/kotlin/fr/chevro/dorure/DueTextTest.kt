package fr.chevro.dorure

import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.CloseReason
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

class DueTextTest {
    private val today = LocalDate.of(2026, 12, 30)
    private val locale = Locale.getDefault()

    @Before
    fun speakEnglish() = Locale.setDefault(Locale.ENGLISH)

    @After
    fun reset() = Locale.setDefault(locale)

    @Test
    fun aNearDayHasAName() {
        val texts = listOf(-7L, -1, 0, 1, 2).map { dayText(today.plusDays(it), today) }
        assertEquals(
            listOf("Wed 23 Dec", "Yesterday", "Today", "Tomorrow", "Fri 1 Jan 2027"),
            texts
        )
    }

    @Test
    fun aTaskDoesNotRepeatTheDayOfItsHeader() {
        val zone = ZoneId.of("Europe/Paris")
        val time = Instant.parse("2026-12-30T13:00:00Z")

        fun text(time: Instant?, header: LocalDate?, is24Hour: Boolean = true) =
            dueText(today, time, today, header, is24Hour, zone)
        assertEquals("Today", text(null, null))
        assertEquals("Today 14:00", text(time, null))
        assertEquals("14:00", text(time, today))
        assertEquals("2:00 PM", text(time, today, is24Hour = false))
        assertEquals("", text(null, today))
    }

    @Test
    fun aStartShowsOnlyWhileItIsAhead() {
        val zone = ZoneId.of("Europe/Paris")
        val now = Instant.parse("2026-12-30T13:00:00Z")

        fun text(days: Long, time: Instant?, is24Hour: Boolean = true, isClosed: Boolean = false) =
            startText(today.plusDays(days), time, today, now, is24Hour, isClosed, zone)
        assertEquals("Starts 15:00", text(0, now.plusSeconds(3600)))
        assertEquals("Starts 3:00 PM", text(0, now.plusSeconds(3600), is24Hour = false))
        assertEquals(null, text(0, now))
        assertEquals(null, text(0, null))
        assertEquals(null, text(-1, null))
        assertEquals("Starts tomorrow", text(1, now.plusSeconds(86_400)))
        assertEquals(
            "Starts Thu 31 Dec",
            startText(today.plusDays(1), null, today.minusDays(3), now, true, false)
        )
        assertEquals(null, text(1, null, isClosed = true))
    }

    @Test
    fun aMergeNamesItsNumber() {
        fun text(url: String?) = closeText(CloseReason(CloseKind.MERGED_PR, url, null, null))
        assertEquals("Merged #408", text("https://github.com/a/b/pull/408"))
        assertEquals("Merged #408", text("https://github.com/a/2/pull/408/files?w=1#r99"))
        assertEquals("Merged PR", text("https://example.com/changes/v2"))
        assertEquals("Merged PR", text(null))
    }
}
