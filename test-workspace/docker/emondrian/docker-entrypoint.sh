#!/bin/sh
# eMondrian test-suite entrypoint:
#  1. Explode emondrian.war when Tomcat skipped explosion
#     (bind-mounted files pre-create webapps/emondrian/, making it newer
#      than the WAR, so Tomcat never unpacks it).
#  2. Overlay the test-suite configuration + MySQL JDBC driver.
#  3. Start Tomcat.
set -e

WEBAPP=/usr/local/tomcat/webapps/emondrian
WAR=/usr/local/tomcat/webapps/emondrian.war

if [ ! -f "$WEBAPP/WEB-INF/web.xml" ]; then
  echo "Exploding emondrian.war ..."
  rm -rf "$WEBAPP"
  mkdir -p "$WEBAPP"
  (cd "$WEBAPP" && jar xf "$WAR")
  echo "WAR exploded."
fi

echo "Overlaying test-suite configuration ..."
cp -f /emondrian-config/datasources.xml "$WEBAPP/WEB-INF/datasources.xml"
cp -f /emondrian-config/mondrian.properties "$WEBAPP/WEB-INF/classes/mondrian.properties"
mkdir -p "$WEBAPP/WEB-INF/queries"
cp -f /emondrian-config/FoodMart.xml "$WEBAPP/WEB-INF/queries/FoodMart.xml"

if ls /opt/jdbc/*.jar >/dev/null 2>&1; then
  echo "Installing JDBC drivers ..."
  cp -f /opt/jdbc/*.jar "$WEBAPP/WEB-INF/lib/"
fi

echo "Starting Tomcat: $@"
exec "$@"
