import java.io.File
import org.gradle.api.DefaultTask
import org.gradle.api.GradleException
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.TaskAction

abstract class BuildTask : DefaultTask() {
    @Input
    var rootDirRel: String? = null
    @Input
    var projectDir: String? = null
    @Input
    var target: String? = null
    @Input
    var release: Boolean? = null

    @TaskAction
    fun assemble() {
        // Windows 当前账号不能创建符号链接。tauri CLI 会在这里失败。
        // 动态库已由 `tauri android build` 编好并复制到 jniLibs，这一步只确认文件在。
        val targetName = target ?: throw GradleException("target cannot be null")
        val abi = when (targetName) {
            "aarch64" -> "arm64-v8a"
            "armv7" -> "armeabi-v7a"
            "i686" -> "x86"
            "x86_64" -> "x86_64"
            else -> throw GradleException("unknown target $targetName")
        }
        val so = File(projectDir, "src/main/jniLibs/$abi/libauraclash_lib.so")
        if (!so.isFile) {
            throw GradleException("缺少 ${so.path}，请先编译 Android 动态库")
        }
        logger.lifecycle("使用已编译的 ${so.path}")
    }
}