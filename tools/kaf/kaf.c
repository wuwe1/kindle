// kaf：冒充 Amazon framework 的 lipc 服务 com.lab126.kaf，发布整数属性 frameworkStarted=1。
//
// 为什么需要：停掉原生界面（stop lab126_gui）后，powerd 按电源键时要按「整数」读
// com.lab126.kaf frameworkStarted，读不到就认为“启动画面还在”，忽略电源键，设备无法休眠
// （2026-12-04 实测，见 docs/power.md）。KOReader 停 framework 时做的是同一件事。
//
// 设备上的 lipc-daemon 只能发布字符串属性，所以自己写。运行时 dlopen 设备自带的 liblipc.so.1
// （Amazon 版权），仓库里不放它的任何文件；函数签名取自 openlipc.h（MIT，https://github.com/Arkq/openlipc）。
// 用 zig cc 针对设备的 glibc 2.20 交叉编译，见 scripts/build-kaf.sh。
// 输出用 dprintf(2, …)，不要引用 stderr/stdout 等 glibc 数据对象：zig 编出的程序一引用它们，
// 在设备上进 main 之前就段错误（实测，根因未查明）。build-kaf.sh 会检查并拒绝这样的二进制。
#include <dlfcn.h>
#include <stdio.h>
#include <unistd.h>

enum { OPEN_RETRIES = 60 };

typedef void LIPC;
typedef int LIPCcode; // LIPC_OK = 0
typedef LIPCcode (*LipcPropCallback)(LIPC *lipc, const char *property, void *value, void *data);

static LIPCcode get_one(LIPC *lipc, const char *property, void *value, void *data) {
	(void)lipc, (void)property, (void)data;
	*(int *)value = 1; // openlipc.h：整数 getter 把值写到 *value
	return 0;
}

int main(void) {
	void *lib = dlopen("liblipc.so.1", RTLD_NOW);
	if (!lib) {
		dprintf(2, "kaf: dlopen liblipc.so.1 失败：%s\n", dlerror());
		return 1;
	}
	LIPC *(*open)(const char *) = (LIPC * (*)(const char *)) dlsym(lib, "LipcOpen");
	LIPCcode (*reg)(LIPC *, const char *, LipcPropCallback, LipcPropCallback, void *) =
		(LIPCcode(*)(LIPC *, const char *, LipcPropCallback, LipcPropCallback, void *))dlsym(lib, "LipcRegisterIntProperty");
	if (!open || !reg) {
		dprintf(2, "kaf: liblipc.so.1 里找不到 LipcOpen / LipcRegisterIntProperty\n");
		return 1;
	}
	// 刚 stop lab126_gui 时，原生界面占用的这个名字要过一会儿才释放（实测开机自启时首次失败，
	// 几十秒后再试成功），所以重试。
	LIPC *lipc = NULL;
	for (int i = 0; i < OPEN_RETRIES && !(lipc = open("com.lab126.kaf")); i++)
		sleep(1);
	if (!lipc) {
		dprintf(2, "kaf: LipcOpen(com.lab126.kaf) %d 秒内一直失败（名字被占用：原生界面还在跑？）\n", OPEN_RETRIES);
		return 1;
	}
	LIPCcode rc = reg(lipc, "frameworkStarted", get_one, NULL, NULL);
	if (rc != 0) {
		dprintf(2, "kaf: 注册 frameworkStarted 失败：%d\n", rc);
		return 1;
	}
	dprintf(2, "kaf: 已发布 com.lab126.kaf frameworkStarted=1\n");
	for (;;) pause(); // 回调由 liblipc 自己的线程分派（实测）
}
